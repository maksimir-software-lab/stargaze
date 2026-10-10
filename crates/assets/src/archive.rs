//! A flat archive of named blobs: `SGZA`, version, entry count, then for each entry
//! its name length (u16), name, offset (u64) and length (u64), then the data.

use thiserror::Error;

const MAGIC: [u8; 4] = *b"SGZA";
const VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("archive is truncated")]
    Truncated,
    #[error("not a stargaze archive")]
    Magic,
    #[error("unsupported archive version {0}")]
    Version(u32),
    #[error("archive entry name is not UTF-8")]
    Name,
}

pub struct Archive<'a> {
    entries: Vec<(&'a str, &'a [u8])>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], ArchiveError> {
        let slice = self
            .bytes
            .get(self.offset..self.offset + length)
            .ok_or(ArchiveError::Truncated)?;

        self.offset += length;

        Ok(slice)
    }

    fn array<const LENGTH: usize>(&mut self) -> Result<[u8; LENGTH], ArchiveError> {
        self.take(LENGTH)?
            .try_into()
            .map_err(|_| ArchiveError::Truncated)
    }
}

impl<'a> Archive<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ArchiveError> {
        let mut reader = Reader { bytes, offset: 0 };

        if reader.array::<4>()? != MAGIC {
            return Err(ArchiveError::Magic);
        }

        let version = u32::from_le_bytes(reader.array()?);

        if version != VERSION {
            return Err(ArchiveError::Version(version));
        }

        let count = u32::from_le_bytes(reader.array()?);
        let headers = (0..count)
            .map(|_| {
                let name_length = usize::from(u16::from_le_bytes(reader.array()?));
                let name = std::str::from_utf8(reader.take(name_length)?)
                    .map_err(|_| ArchiveError::Name)?;
                let offset = u64::from_le_bytes(reader.array()?) as usize;
                let length = u64::from_le_bytes(reader.array()?) as usize;

                Ok((name, offset, length))
            })
            .collect::<Result<Vec<_>, ArchiveError>>()?;
        let entries = headers
            .into_iter()
            .map(|(name, offset, length)| {
                bytes
                    .get(offset..offset + length)
                    .map(|data| (name, data))
                    .ok_or(ArchiveError::Truncated)
            })
            .collect::<Result<_, _>>()?;

        Ok(Self { entries })
    }

    pub fn get(&self, name: &str) -> Option<&'a [u8]> {
        self.entries
            .iter()
            .find(|(entry_name, _)| *entry_name == name)
            .map(|(_, data)| *data)
    }

    /// Entries whose name starts with `prefix`, in archive order.
    pub fn with_prefix<'b>(
        &'b self,
        prefix: &'b str,
    ) -> impl Iterator<Item = (&'a str, &'a [u8])> + 'b {
        self.entries
            .iter()
            .filter(move |(name, _)| name.starts_with(prefix))
            .copied()
    }
}

pub fn encode_archive(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let header_length: usize = 12
        + entries
            .iter()
            .map(|(name, _)| 2 + name.len() + 16)
            .sum::<usize>();
    let mut output = Vec::with_capacity(
        header_length + entries.iter().map(|(_, data)| data.len()).sum::<usize>(),
    );
    let mut offset = header_length;

    output.extend_from_slice(&MAGIC);
    output.extend_from_slice(&VERSION.to_le_bytes());
    output.extend_from_slice(
        &u32::try_from(entries.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );

    for (name, data) in entries {
        output.extend_from_slice(&u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes());
        output.extend_from_slice(name.as_bytes());
        output.extend_from_slice(&(offset as u64).to_le_bytes());
        output.extend_from_slice(&(data.len() as u64).to_le_bytes());
        offset += data.len();
    }

    for (_, data) in entries {
        output.extend_from_slice(data);
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archives_round_trip() {
        let bytes = encode_archive(&[
            ("sprites/m31".to_owned(), vec![1, 2, 3]),
            ("milky_way".to_owned(), vec![9]),
        ]);
        let archive = Archive::parse(&bytes).expect("valid archive");

        assert_eq!(archive.get("milky_way"), Some([9].as_slice()));
        assert_eq!(archive.with_prefix("sprites/").count(), 1);
    }
}
