//! Only retain the selected bytes. Check cancellation even inside a very long line.
use serde_json::{Value, json};
use std::io::BufRead;
use tokio_util::sync::CancellationToken;

const MAX_BYTES: usize = 64 * 1024;

pub(crate) fn read_range(
    mut reader: impl BufRead,
    path: &str,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let start = args["offset"].as_u64().unwrap_or(1).saturating_sub(1);
    let limit = args["limit"]
        .as_u64()
        .filter(|n| *n > 0)
        .unwrap_or(u64::MAX);
    let mut skipped = 0;
    let mut selected = 0;
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut skipping_line = false;
    while selected < limit {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let buf = reader.fill_buf().map_err(|e| format!("read {path}: {e}"))?;
        if buf.is_empty() {
            skipped += u64::from(skipping_line);
            break;
        }
        let newline = buf.iter().position(|&b| b == b'\n');
        let count = newline.map_or(buf.len(), |n| n + 1);
        if skipped < start {
            skipping_line = newline.is_none();
            skipped += u64::from(newline.is_some());
        } else {
            let take = count.min(MAX_BYTES - bytes.len());
            bytes.extend_from_slice(&buf[..take]);
            if take < count {
                if args["allow_partial"] != true {
                    return Err("structured result exceeds 64 KiB, reduce limit".into());
                }
                truncated = true;
                break;
            }
            selected += u64::from(newline.is_some());
        }
        reader.consume(count);
    }
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(e) if truncated && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap()
        }
        Err(e) => return Err(format!("read {path}: {e}")),
    };
    let lines: Vec<Value> = text.split_inclusive('\n').map(Value::from).collect();
    let mut result = json!({"path":path, "offset":skipped+1});
    result["lines"] = Value::Array(lines);
    if truncated {
        result["truncated"] = json!(true);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    #[test]
    fn stops_at_requested_line_and_preserves_endings() {
        let mut data = &b"skip\r\ntwo\r\n\xff"[..];
        let cancel = CancellationToken::new();
        let read = read_range(&mut data, "x", &json!({"offset":2,"limit":1}), &cancel).unwrap();
        assert_eq!(read, json!({"path":"x","offset":2,"lines":["two\r\n"]}));
        assert_eq!(data, b"\xff");
        assert!(read_range(data, "x", &json!({}), &cancel).is_err());
        assert_eq!(
            read_range(&b"last"[..], "x", &json!({"offset":99}), &cancel).unwrap()["offset"],
            2
        );
    }

    #[test]
    fn cancellation_interrupts_skipping_a_long_line() {
        let cancel = CancellationToken::new();
        let mut reads = 0;
        struct CancelOnRead<'a>(&'a CancellationToken, &'a mut usize);
        impl std::io::Read for CancelOnRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                *self.1 += 1;
                assert_eq!(*self.1, 1, "read after cancellation");
                self.0.cancel();
                buf.fill(b'x');
                Ok(buf.len())
            }
        }
        let reader = BufReader::new(CancelOnRead(&cancel, &mut reads));
        let err = read_range(reader, "x", &json!({"offset":2}), &cancel).unwrap_err();
        assert_eq!(err, "cancelled");
        assert_eq!(reads, 1);
    }

    #[test]
    fn long_lines_are_bounded_and_partial_utf8_is_not_returned() {
        let text = format!("{}界\nend", "a".repeat(MAX_BYTES - 1));
        let read = |args| {
            read_range(
                BufReader::with_capacity(7, text.as_bytes()),
                "x",
                &args,
                &CancellationToken::new(),
            )
        };
        assert!(read(json!({})).unwrap_err().contains("64 KiB"));
        let partial = read(json!({"allow_partial":true})).unwrap();
        assert_eq!(partial["truncated"], true);
        assert_eq!(partial["lines"][0].as_str().unwrap().len(), MAX_BYTES - 1);
        assert_eq!(read(json!({"offset":2})).unwrap()["lines"], json!(["end"]));
    }
}
