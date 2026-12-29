//! In-memory pipes and synthetic screenshots only. No reader or model is started.
use std::io::{self, Cursor, Read};

use fasthub::{
    ocr::{Answer, Error, Reply, Request},
    shot::{Do, Picker},
};
use fasthub_core::{
    capture::{Mark, Point, Rect, Screen, Shot},
    clipboard::{Content, CopyResult, MOST_TEXT_BYTES},
    image::Image,
};
use serde_json::Value;

#[path = "support/ocr.rs"]
mod wire;
use wire::{reply, READY};

fn request() -> Request {
    Request::new(&Shot::new(Image::black(3, 2).unwrap())).unwrap()
}

/// No real process is involved. Simulate a successful exit.
fn exited(reply: Reply) -> Result<Answer, Error> {
    reply.after_exit(Some(0))
}

fn read(bytes: &[u8]) -> Result<Content, Error> {
    request().exchange(io::sink(), READY.chain(bytes)).and_then(exited).map(Answer::into_content)
}

#[test]
fn a_complete_answer_from_a_failed_or_missing_reader_is_not_usable() {
    for bytes in [reply(&[vec!["好"]]), reply(&[]), reply(&[vec![" ", "　"]])] {
        for exit in [Some(1), Some(2), Some(u32::MAX), None] {
            let response = request().exchange(io::sink(), READY.chain(bytes.as_slice()));
            assert_eq!(response.and_then(|r| r.after_exit(exit)), Err(Error::Io));
        }
    }
}

#[test]
fn only_a_successful_reader_can_report_no_text() {
    for bytes in [reply(&[]), reply(&[vec![]]), reply(&[vec![" ", "　"]])] {
        let response = request().exchange(io::sink(), READY.chain(bytes.as_slice())).unwrap();
        assert_eq!(response.after_exit(Some(0)), Err(Error::Empty));
    }
}

#[test]
fn only_the_current_result_can_be_copied_once() {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let screen = Screen { area: Rect::new(0, 0, 3, 2).unwrap(), image: Image::black(3, 2).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap().with_ocr(send);
    picker.act(Do::Enter);
    picker.act(Do::CopyText);
    jobs.try_recv().unwrap().run(|request, cancelled| {
        picker.act(Do::Back);
        picker.act(Do::CopyText);
        assert!(cancelled());
        request.exchange(io::sink(), READY.chain(reply(&[vec!["舊"]]).as_slice())).and_then(exited)
    });
    assert!(picker.is_reading());
    assert!(!picker.poll_text(|_| panic!("old reply")));
    jobs.try_recv().unwrap().run(|request, cancelled| {
        assert!(!cancelled());
        request.exchange(io::sink(), READY.chain(reply(&[vec!["新"]]).as_slice())).and_then(exited)
    });
    assert!(picker.poll_text(|text| {
        assert_eq!(text, &Content::Text("新".to_string().into()));
        CopyResult::Copied
    }));
    assert!(!picker.poll_text(|_| panic!("already copied")));
    assert!(!picker.is_reading());
}

fn waiting_to_copy() -> Picker {
    let (send, jobs) = std::sync::mpsc::sync_channel(1);
    let screen = Screen { area: Rect::new(0, 0, 3, 2).unwrap(), image: Image::black(3, 2).unwrap() };
    let mut picker = Picker::new(vec![screen], vec![], Point { x: 1, y: 1 }).unwrap().with_ocr(send);
    picker.act(Do::Enter);
    picker.act(Do::CopyText);
    let reply = reply(&[vec!["字"]]);
    let job = jobs.try_recv().unwrap();
    job.run(|request, _| request.exchange(io::sink(), READY.chain(reply.as_slice())).and_then(exited));
    picker
}

#[test]
fn retries_are_bounded_and_never_rerun_the_reader() {
    let mut picker = waiting_to_copy();
    for _ in 0..4 {
        assert!(!picker.poll_text(|_| CopyResult::Busy));
        assert!(picker.is_reading());
        assert_eq!(picker.act(Do::Copy), None);
    }
    assert!(picker.poll_text(|text| {
        assert_eq!(text, &Content::Text("字".to_owned().into()));
        CopyResult::Copied
    }));
    assert!(!picker.is_reading());

    let mut picker = waiting_to_copy();
    for _ in 0..5 {
        assert!(!picker.poll_text(|_| CopyResult::Busy));
    }
    assert!(picker.is_editing() && !picker.is_reading());
    assert!(!picker.poll_text(|_| panic!("too many attempts")));
}

#[test]
fn cancelling_or_refusing_a_copy_discards_the_waiting_text() {
    let failed = CopyResult::Failed(Some(8));
    let cleared = CopyResult::Cleared(Some(5));
    for next in [None, Some(CopyResult::Changed), Some(failed), Some(cleared)] {
        let mut picker = waiting_to_copy();
        assert!(!picker.poll_text(|_| CopyResult::Busy));
        if let Some(result) = next {
            assert!(!picker.poll_text(|_| result));
        } else {
            picker.act(Do::Back);
        }
        assert!(picker.is_editing() && !picker.is_reading());
        assert!(!picker.poll_text(|_| panic!("the result is gone")));
    }
}

#[test]
fn plain_lines_reject_all_c0_and_c1_controls_and_allow_combining_marks() {
    use fasthub_core::text::is_plain_line;
    for c in ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}') {
        assert!(!is_plain_line(['a', c, 'b'].into_iter()), "{c:?}");
        assert_eq!(read(&reply(&[vec!["a", &c.to_string(), "b"]])), Err(Error::Invalid));
    }
    assert!(is_plain_line("e\u{301}葛\u{e0100}".chars()));
    for range in [
        '\u{180b}'..='\u{180f}',
        '\u{200b}'..='\u{200f}',
        '\u{2028}'..='\u{202e}',
        '\u{2060}'..='\u{206f}',
        '\u{fff0}'..='\u{fffb}',
        '\u{13430}'..='\u{1343f}',
        '\u{1bca0}'..='\u{1bca3}',
        '\u{1d173}'..='\u{1d17a}',
        '\u{e0000}'..='\u{e00ff}',
        '\u{e01f0}'..='\u{e0fff}',
    ] {
        for c in range {
            assert!(!is_plain_line(['a', c, 'b'].into_iter()), "{c:?}");
        }
    }
}

#[test]
fn clipboard_text() {
    let cases: Value = serde_json::from_str(include_str!("../../../testcases/ocr.json")).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let lines: Vec<Vec<&str>> = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_array().unwrap().iter().map(|part| part.as_str().unwrap()).collect())
            .collect();
        let expected = match case["error"].as_str() {
            Some("Invalid") => Err(Error::Invalid),
            Some("Empty") => Err(Error::Empty),
            None => Ok(Content::Text(case["text"].as_str().unwrap().to_owned().into())),
            _ => panic!(),
        };
        assert_eq!(read(&reply(&lines)), expected, "{}", case["name"]);
    }
}

#[test]
fn only_the_finished_pixels_go_to_the_reader() {
    let rows = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    let mut shot = Shot::new(Image::from_screen(2, 2, &rows).unwrap());
    shot.add(Mark::Cover(Rect::new(1, 0, 2, 1).unwrap()));
    let mut sent = Vec::new();
    let result = Request::new(&shot).unwrap().exchange(&mut sent, READY.chain(READY));
    assert_eq!(result.and_then(exited), Err(Error::Empty));
    assert_eq!(sent, [2, 0, 0, 0, 2, 0, 0, 0, 1, 2, 3, 0, 0, 0, 0, 0, 9, 10, 11, 0, 13, 14, 15, 0]);
}

#[test]
fn picture_blocks_keep_every_pixel_in_order_and_clear_the_padding() {
    // Two 4096-pixel boundaries fall inside rows. The final block is short.
    let mut rows = Vec::new();
    for i in 0..(129u16 * 65) {
        let [lo, hi] = i.to_le_bytes();
        rows.extend([lo, hi, lo ^ hi, 0xff]);
    }
    let mut shot = Shot::new(Image::from_screen(129, 65, &rows).unwrap());
    shot.add(Mark::Cover(Rect::new(96, 31, 99, 32).unwrap()));
    let mut sent = Vec::new();
    let result = Request::new(&shot).unwrap().exchange(&mut sent, READY.chain(READY));
    assert_eq!(result.and_then(exited), Err(Error::Empty));
    assert_eq!(&sent[..8], &[129, 0, 0, 0, 65, 0, 0, 0]);
    assert_eq!(sent.len(), 8 + rows.len());
    for (i, pixel) in sent[8..].chunks_exact(4).enumerate() {
        // Row 31 begins at pixel 3999. The cover crosses the first block boundary.
        if (4095..4098).contains(&i) {
            assert_eq!(pixel, [0; 4]);
        } else {
            assert_eq!(&pixel[..3], &rows[i * 4..i * 4 + 3]);
            assert_eq!(pixel[3], 0);
        }
    }
}

#[test]
fn no_pixels_before_a_complete_empty_greeting() {
    let nonempty = reply(&[vec!["x"]]);
    for greeting in [&READY[..8], &[5, 0, 0, 0, 2, 0, 0, 0, 0], nonempty.as_slice(), &[255; 4]] {
        let mut sent = Vec::new();
        assert!(request().exchange(&mut sent, greeting).is_err());
        assert!(sent.is_empty());
    }
}

#[test]
fn no_partial_or_trailing_answer() {
    // Reject an impossible length before trying to read even one byte of the body.
    for size in 0u32..5 {
        assert_eq!(read(&size.to_le_bytes()), Err(Error::Invalid));
    }
    assert_eq!(read(&[4, 0, 0, 0, 1, 0, 0, 0]), Err(Error::Invalid));
    assert_eq!(read(&5u32.to_le_bytes()), Err(Error::Io));
    assert_eq!(read(READY), Err(Error::Empty));
    let limit = u32::try_from(fast_ocr::LONGEST_ANSWER).unwrap();
    assert_eq!(read(&limit.to_le_bytes()), Err(Error::Io));
    assert_eq!(read(&(limit + 1).to_le_bytes()), Err(Error::Invalid));
    let good = reply(&[vec!["ok"], vec!["好"]]);
    for end in 0..good.len() {
        assert_eq!(read(&good[..end]), Err(Error::Io));
    }
    assert_eq!(read(&[good.as_slice(), &[0]].concat()), Err(Error::Invalid));
    assert_eq!(read(&[255; 4]), Err(Error::Invalid));
    for (index, bad) in [(4, 0), (5, 3), (61, 0), (62, 255)] {
        let mut wrong = good.clone();
        wrong[index] = bad;
        assert_eq!(read(&wrong), Err(Error::Invalid));
    }
    let mut wrong = good;
    wrong[9..17].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(read(&wrong), Err(Error::Invalid));
}

#[test]
fn interrupted_end_of_stream_is_not_a_failure_or_an_end_marker() {
    struct InterruptOnce(bool);
    impl Read for InterruptOnce {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            if std::mem::take(&mut self.0) {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(0)
            }
        }
    }

    let good = reply(&[vec!["好"]]);
    let check = |tail: &[u8]| {
        let pipe = READY.chain(good.as_slice()).chain(InterruptOnce(true)).chain(tail);
        request().exchange(io::sink(), pipe).and_then(exited).map(Answer::into_content)
    };
    assert_eq!(check(&[]), Ok(Content::Text("好".to_owned().into())));
    assert_eq!(check(&[1]), Err(Error::Invalid));
}

#[test]
fn text_at_the_limit_is_not_shortened() {
    let block = "字".repeat(85);
    let row = vec![block.as_str(); 8_224];
    let mut lines = [row.clone(), row];
    let extra = "x".repeat(MOST_TEXT_BYTES - 2 - 2 * 8_224 * 255);
    lines[1].push(&extra);
    let Ok(Content::Text(text)) = read(&reply(&lines)) else { panic!() };
    assert_eq!(text.len(), MOST_TEXT_BYTES);
    lines[1].push("x");
    assert_eq!(read(&reply(&lines)), Err(Error::TooLarge));
}

#[test]
fn the_size_of_the_picture_is_checked_first() {
    let shot = |w, h| Shot::new(Image::black(w, h).unwrap());
    assert!(Request::new(&shot(10_000, 1)).is_ok());
    assert!(Request::new(&shot(1, 10_000)).is_ok());
    assert!(Request::new(&shot(5_000, 5_000)).is_ok());
    for (w, h) in [(10_001, 1), (1, 10_001), (5_000, 5_001)] {
        assert!(matches!(Request::new(&shot(w, h)), Err(Error::TooLarge)));
    }
}

#[test]
fn an_incomplete_write_cannot_produce_a_result() {
    let mut sent = [0; 9];
    let answer = reply(&[vec!["no"]]);
    let result = request().exchange(Cursor::new(sent.as_mut_slice()), READY.chain(&*answer));
    assert_eq!(result, Err(Error::Io));
}
