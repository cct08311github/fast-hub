//! Synthetic FastOcr v1 messages for the protocol and Windows overlay tests.
pub const READY: &[u8] = &[5, 0, 0, 0, 1, 0, 0, 0, 0];

/// Make a v1 answer including its length. One character may have several code points.
pub fn reply(lines: &[Vec<&str>]) -> Vec<u8> {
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
