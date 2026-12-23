//! The `data` of the events of a `text/event-stream` body, read chunk by chunk.

#[derive(Debug, Default)]
pub(super) struct EventParser {
    /// The bytes of the line not yet ended.
    line: Vec<u8>,
    /// The `data` lines of the event not yet ended.
    data: String,
}

impl EventParser {
    /// Takes the next chunk and returns the data of the events it completed. Events without
    /// data (keep-alives) are dropped.
    pub(super) fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut events = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = String::from_utf8_lossy(&self.line);
            let line = line.trim_end_matches('\r');
            if line.is_empty() {
                if !self.data.is_empty() {
                    events.push(std::mem::take(&mut self.data));
                }
            } else if let Some(value) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(value.strip_prefix(' ').unwrap_or(value));
            }
            self.line.clear();
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_found_across_chunks_and_only_their_data_is_kept() {
        let mut parser = EventParser::default();
        assert!(
            parser
                .push(b": ping\r\n\r\nevent: message\ndata: {\"a\":")
                .is_empty()
        );
        assert!(parser.push(b"1,\ndata:\"b\":2}\r\n").is_empty());
        assert_eq!(parser.push(b"\r\n"), ["{\"a\":1,\n\"b\":2}"]);
    }
}
