use std::io;

use crate::core::reader::Reader;

pub struct RangeReader {
    source: Box<dyn Reader>,
    offset: u64,
    length: u64,
}

pub(crate) fn check_range(offset: u64, length: u64, source_length: u64) -> io::Result<()> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "reader range overflow"))?;
    if end > source_length {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "reader range extends past its source",
        ));
    }
    Ok(())
}

impl RangeReader {
    pub fn new(source: Box<dyn Reader>, offset: u64, length: u64) -> io::Result<Self> {
        check_range(offset, length, source.len())?;
        Ok(Self {
            source,
            offset,
            length,
        })
    }
}

impl Reader for RangeReader {
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() || offset >= self.length {
            return Ok(0);
        }

        let available = usize::try_from(self.length - offset).unwrap_or(usize::MAX);
        let requested = buffer.len().min(available);
        // The constructor checked self.offset + self.length, and offset < self.length.
        let count = self
            .source
            .read_at(self.offset + offset, &mut buffer[..requested])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "source ended inside reader range",
            ));
        }
        if count > requested {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source reported more bytes than requested",
            ));
        }
        Ok(count)
    }

    fn check_stable(&mut self) -> io::Result<()> {
        self.source.check_stable()
    }

    fn len(&self) -> u64 {
        self.length
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readers::inline_reader::InlineReader;

    #[test]
    fn rejects_an_oversized_response_at_the_last_addressable_byte() {
        struct InvalidReader;
        impl Reader for InvalidReader {
            fn len(&self) -> u64 {
                u64::MAX
            }

            fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                assert_eq!(offset, u64::MAX - 1);
                assert_eq!(buf.len(), 1);
                Ok(2)
            }
        }

        let mut reader = RangeReader::new(Box::new(InvalidReader), u64::MAX - 3, 3).unwrap();
        let err = reader.read_at(2, &mut [0; 4]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn exposes_only_the_selected_source_range() {
        let mut reader =
            RangeReader::new(Box::new(InlineReader::new(b"0123456789".to_vec())), 3, 4).unwrap();
        let mut output = [0; 8];

        assert_eq!(reader.read_at(1, &mut output).unwrap(), 3);
        assert_eq!(&output[..3], b"456");
        assert_eq!(reader.len(), 4);
        assert_eq!(reader.read_at(4, &mut output).unwrap(), 0);
    }
}
