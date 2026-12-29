//! In-memory pipes and synthetic screenshots only. No reader or model is started.
use std::io::{self, Cursor, Read};

use fasthub::{
    ocr::{Answer, Error, Request},
    shot::{Do, Picker},
};
use fasthub_core::{
    capture::{Mark, Point, Rect, Screen, Shot},
    clipboard::{Content, MOST_TEXT_BYTES},
    image::Image,
};
use serde_json::Value;

const READY: &[u8] = &[5, 0, 0, 0, 1, 0, 0, 0, 0];

fn request() -> Request {
    Request::new(&Shot::new(Image::black(3, 2).unwrap())).unwrap()
}

/// Make a v1 answer including its length. One character may have several code points.
fn reply(lines: &[Vec<&str>]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 0, 1];
    bytes.extend((lines.len() as u32).to_le_bytes());
    for line in lines {
        for number in [0.0f64, 0.0, 3.0, 1.0, 0.0, 0.92] {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend((line.len() as u32).to_le_bytes());
        for part in line {
            bytes.push(u8::try_from(part.len()).unwrap());
            bytes.extend(part.as_bytes());
            bytes.extend(0f64.to_le_bytes());
            bytes.extend(1f64.to_le_bytes());
        }
    }
    let size = (bytes.len() - 4) as u32;
    bytes[..4].copy_from_slice(&size.to_le_bytes());
    bytes
}

fn read(bytes: &[u8]) -> Result<Content, Error> {
    request().exchange(io::sink(), READY.chain(bytes)).map(Answer::into_content)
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
        request.exchange(io::sink(), READY.chain(reply(&[vec!["舊"]]).as_slice()))
    });
    assert!(picker.is_reading());
    assert_eq!(picker.poll_text(), None);
    jobs.try_recv().unwrap().run(|request, cancelled| {
        assert!(!cancelled());
        request.exchange(io::sink(), READY.chain(reply(&[vec!["新"]]).as_slice()))
    });
    assert_eq!(picker.poll_text(), Some(Content::Text("新".to_string().into())));
    assert_eq!(picker.poll_text(), None);
    assert!(!picker.is_reading());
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
    assert_eq!(result, Err(Error::Empty));
    assert_eq!(sent, [2, 0, 0, 0, 2, 0, 0, 0, 1, 2, 3, 0, 0, 0, 0, 0, 9, 10, 11, 0, 13, 14, 15, 0]);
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
    let good = reply(&[vec!["ok"], vec!["好"]]);
    for end in 0..good.len() {
        assert!(read(&good[..end]).is_err());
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
