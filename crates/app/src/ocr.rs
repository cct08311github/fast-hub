//! The client side of one FastOcr v1 exchange. No executable, model or file name is part of the request.
#![forbid(unsafe_code)]
use std::{
    io::{Read, Write},
    sync::{
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc, Mutex, Weak,
    },
};

use fasthub_core::{
    capture::Shot,
    clipboard::{Content, CopyResult, MOST_TEXT_BYTES},
    image::Image,
    text::is_plain_line,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooLarge,
    Invalid,
    Empty,
    Io,
    Busy,
    Unavailable,
    Stopped,
    Cancelled,
    TimedOut,
    NoClipboardState,
    NoTimer,
    Changed,
    CopyFailed,
    ClipboardCleared,
}

impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::TooLarge => "圖片或文字太大，請縮小選取範圍",
            Self::Invalid => "辨識結果無法安全複製，請重新框選",
            Self::Empty => "沒有辨識到文字，請重新框選",
            Self::Io => "文字辨識中斷，請再試一次",
            Self::Busy => "仍在處理上一張截圖，請稍後再試",
            Self::Unavailable => "文字辨識尚未啟用，仍可複製圖片",
            Self::Stopped => "文字辨識已停止，請重新啟動 FastHub",
            Self::Cancelled => "已取消文字辨識",
            Self::TimedOut => "文字辨識逾時，請縮小範圍再試",
            Self::NoClipboardState => "無法確認剪貼簿狀態，未開始辨識",
            Self::NoTimer => "無法啟動計時器，未開始辨識",
            Self::Changed => "剪貼簿狀態已變更，未複製文字",
            Self::CopyFailed => "無法寫入剪貼簿，請再試一次",
            Self::ClipboardCleared => "寫入失敗，原剪貼簿內容可能已清除",
        }
    }
}

/// One private reply channel per request. Closing or cancelling the selection drops the only receiver.
pub(crate) struct Pending {
    reply: Receiver<Result<Answer, Error>>,
    // Keep the single zeroizing result only until the next timer tick or cancellation.
    ready: Option<Content>,
    retries_left: u8,
    // A queued job must not keep pixels alive after a lock or cancellation.
    _request: Arc<Mutex<Option<Request>>>,
}

pub struct Job {
    request: Weak<Mutex<Option<Request>>>,
    done: SyncSender<Result<Answer, Error>>,
}

impl Pending {
    pub fn submit(jobs: &SyncSender<Job>, shot: &Shot) -> Result<Self, Error> {
        let request = Arc::new(Mutex::new(Some(Request::new(shot)?)));
        let (done, reply) = mpsc::sync_channel(1);
        let job = Job { request: Arc::downgrade(&request), done };
        jobs.try_send(job).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => Error::Busy,
            mpsc::TrySendError::Disconnected(_) => Error::Stopped,
        })?;
        // Four more 50 ms ticks match the ordinary clipboard's short wait without blocking the screenshot controls.
        Ok(Self { reply, ready: None, retries_left: 4, _request: request })
    }

    /// One nonblocking attempt per tick. Only a busy clipboard before any write permits a retry.
    pub fn poll(&mut self, copy: impl FnOnce(&Content) -> CopyResult) -> Option<Result<(), Error>> {
        let text = match self.ready.take() {
            Some(text) => text,
            None => match self.reply.try_recv() {
                Ok(Ok(answer)) => answer.into_content(),
                Ok(Err(error)) => return Some(Err(error)),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => return Some(Err(Error::Io)),
            },
        };
        Some(match copy(&text) {
            CopyResult::Copied => Ok(()),
            CopyResult::Changed => Err(Error::Changed),
            CopyResult::Cleared(_) => Err(Error::ClipboardCleared),
            CopyResult::Busy if self.retries_left > 0 => {
                self.retries_left -= 1;
                self.ready = Some(text);
                return None;
            }
            CopyResult::Busy | CopyResult::Failed(_) => Err(Error::CopyFailed),
        })
    }
}

impl Job {
    /// The worker checks cancellation while supervising the isolated reader, including during a blocked pipe call.
    pub fn run(self, read: impl FnOnce(Request, &dyn Fn() -> bool) -> Result<Answer, Error>) {
        let Some(slot) = self.request.upgrade() else { return };
        let Some(request) = slot.lock().ok().and_then(|mut slot| slot.take()) else { return };
        drop(slot);
        let cancelled = || self.request.strong_count() == 0;
        if !cancelled() {
            let result = read(request, &cancelled);
            _ = self.done.try_send(result);
        }
    }
}

/// Even a valid reply without text is provisional until the supervisor confirms a successful exit.
#[derive(Debug, PartialEq)]
#[must_use]
pub struct Reply(Option<Content>);

impl Reply {
    /// Pass the actual exit code after waiting for termination. None means the exit could not be verified.
    pub fn after_exit(self, code: Option<u32>) -> Result<Answer, Error> {
        if code != Some(0) {
            return Err(Error::Io);
        }
        self.0.map(Answer).ok_or(Error::Empty)
    }
}

/// Only a complete reply followed by a successful exit can be handed back to the selection.
#[derive(Debug, PartialEq)]
pub struct Answer(Content);

impl Answer {
    pub fn into_content(self) -> Content {
        self.0
    }
}

/// A finished selection, never the desktop or an unmarked copy. Debug for Image only prints its dimensions.
#[derive(Debug, PartialEq)]
pub struct Request {
    head: [u8; 8],
    size: (u32, u32),
    image: Image,
}

impl Request {
    pub fn new(shot: &Shot) -> Result<Self, Error> {
        let (width, height) = shot.size();
        let width = u32::try_from(width).map_err(|_| Error::TooLarge)?;
        let height = u32::try_from(height).map_err(|_| Error::TooLarge)?;
        let head = fast_ocr::head(width, height).ok_or(Error::TooLarge)?;
        Ok(Self { head, size: (width, height), image: shot.result() })
    }

    /// For one isolated reader only. Its owner must enforce a deadline and end the reader on cancellation.
    /// The write end is closed after one image. Confirm the exit with `Reply::after_exit`.
    pub fn exchange(self, mut input: impl Write, mut output: impl Read) -> Result<Reply, Error> {
        let mut ready = [0; 9];
        output.read_exact(&mut ready).map_err(|_| Error::Io)?;
        if ready != [5, 0, 0, 0, 1, 0, 0, 0, 0] {
            return Err(Error::Invalid);
        }
        let (width, height) = self.size;
        self.write_picture(&mut input).map_err(|_| Error::Io)?;
        drop(input);

        let mut size = [0; 4];
        output.read_exact(&mut size).map_err(|_| Error::Io)?;
        let size = u32::from_le_bytes(size) as usize;
        if !(5..=fast_ocr::LONGEST_ANSWER).contains(&size) {
            return Err(Error::Invalid);
        }
        let mut bytes = Zeroizing::new(vec![0; size]);
        output.read_exact(&mut bytes).map_err(|_| Error::Io)?;
        // The one-picture reader must close its output. As with read_exact, retry an interrupted read.
        loop {
            match output.read(&mut [0]) {
                Ok(0) => break,
                Ok(_) => return Err(Error::Invalid),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Error::Io),
            }
        }
        let mut lines = fast_ocr::lines(&bytes, width, height).map_err(|_| Error::Invalid)?;
        for line in &lines {
            if !is_plain_line(line.characters.iter().flat_map(|part| part.text.chars())) {
                return Err(Error::Invalid);
            }
        }
        lines.retain(|line| line.characters.iter().any(|part| !part.text.trim().is_empty()));
        if lines.is_empty() {
            return Ok(Reply(None));
        }
        // Allocate once, including the Windows line breaks. Reallocation would leave old copies behind.
        let bytes: usize = lines.iter().flat_map(|line| &line.characters).map(|part| part.text.len()).sum();
        let size = bytes + 2 * (lines.len() - 1);
        if size > MOST_TEXT_BYTES {
            return Err(Error::TooLarge);
        }
        let mut text = Zeroizing::new(String::with_capacity(size));
        for line in lines {
            if !text.is_empty() {
                text.push_str("\r\n");
            }
            for part in line.characters {
                text.push_str(part.text);
            }
        }
        Ok(Reply(Some(Content::Text(text))))
    }

    /// BGR to BGR0 in bounded blocks. Drop the screenshot as soon as the last block has gone.
    fn write_picture(self, input: &mut impl Write) -> std::io::Result<()> {
        input.write_all(&self.head)?;
        const PIXELS: usize = 4096;
        let mut buffer = Zeroizing::new(vec![0; PIXELS * 4]);
        for group in self.image.pixels().chunks(PIXELS * 3) {
            let used = &mut buffer[..group.len() / 3 * 4];
            for (pixel, source) in used.chunks_exact_mut(4).zip(group.chunks_exact(3)) {
                pixel[..3].copy_from_slice(source);
            }
            input.write_all(used)?;
        }
        input.flush()
    }
}
