//! The times Git noted in an index of the files and directories it looked at
//! (gitformat-index).

const STAT: usize = 36;
const CACHE: &[u8] = b"UNTR";
/// The rest is in another file. Git writes this part first.
const SPLIT: &[u8] = b"link";

/// Whether a later change to anything noted would show. Git compares change
/// times by the second, so one in the second already noted would not, once
/// the modification time is put back; unless that is no earlier than the
/// index, when Git looks again. `None` when there is no untracked cache or
/// something here is not as Git writes it.
pub(crate) fn settled(index: &[u8], hash: usize, started: u32) -> Option<bool> {
    let noted = |stat: &mut Bytes<'_>| {
        let changed = stat.number()?;
        stat.take(4)?;
        Some(changed < started || stat.number()? >= started)
    };
    let mut all = true;
    let mut rest = Bytes(index);
    (rest.take(4)? == b"DIRC").then_some(())?;
    let version = rest.number()?;
    (2..=4).contains(&version).then_some(())?;
    for _ in 0..rest.number()? {
        let mut entry = Bytes(rest.take(40)?);
        all &= noted(&mut entry)?;
        rest.take(hash)?;
        rest.rest_of_entry(version, hash)?;
    }
    while rest.0.len() > hash {
        let kind = rest.take(4)?;
        let size = usize::try_from(rest.number()?).ok()?;
        let mut body = Bytes(rest.take(size)?);
        if kind == SPLIT {
            return None;
        }
        if kind != CACHE {
            continue;
        }
        let ident = body.varint()?;
        body.take(ident)?;
        for _ in 0..2 {
            all &= noted(&mut Bytes(body.take(STAT)?))?;
        }
        body.take(4 + 2 * hash)?;
        body.name()?;
        for _ in 0..body.varint()? {
            let files = body.varint()?;
            body.varint()?;
            for _ in 0..=files {
                body.name()?;
            }
        }
        let valid = body.bits()?;
        body.bits()?;
        body.bits()?;
        for _ in 0..valid {
            all &= noted(&mut Bytes(body.take(STAT)?))?;
        }
        return Some(all);
    }
    None
}

pub(crate) fn is_plain(index: &[u8], hash: usize) -> bool {
    let read = || {
        let mut rest = Bytes(index);
        (rest.take(4)? == b"DIRC").then_some(())?;
        let version = rest.number()?;
        for _ in 0..rest.number()? {
            let stat = rest.take(40)?;
            let is_repository = stat.get(26)? & 0xf0 == 0xe0;
            (!is_repository).then_some(())?;
            rest.take(hash)?;
            rest.rest_of_entry(version, hash)?;
        }
        let mut whole = true;
        while rest.0.len() > hash {
            whole &= rest.take(4)? != SPLIT;
            let size = usize::try_from(rest.number()?).ok()?;
            rest.take(size)?;
        }
        Some(whole)
    };
    read() == Some(true)
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn number(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_be_bytes)
    }

    fn rest_of_entry(&mut self, version: u32, hash: usize) -> Option<()> {
        let extended = self.take(2)?.first()? & 0x40 != 0;
        let fixed = 40 + hash + if extended { 4 } else { 2 };
        self.take(fixed - 42 - hash)?;
        if version == 4 {
            self.varint()?;
            self.name()?;
        } else {
            let length = fixed + self.name()?;
            self.take(7 - length % 8)?;
        }
        Some(())
    }

    /// The length of the text before the next NUL, both taken.
    fn name(&mut self) -> Option<usize> {
        let length = self.0.iter().position(|byte| *byte == 0)?;
        self.take(length + 1)?;
        Some(length)
    }

    fn varint(&mut self) -> Option<usize> {
        let mut byte = *self.take(1)?.first()?;
        let mut value = usize::from(byte & 0x7f);
        while byte & 0x80 != 0 {
            byte = *self.take(1)?.first()?;
            value = value.checked_add(1)?.checked_mul(128)? + usize::from(byte & 0x7f);
        }
        Some(value)
    }

    /// How many bits are set in a compressed (EWAH) bitmap: runs, each a word
    /// that tells their value and length, then words as they are.
    fn bits(&mut self) -> Option<u64> {
        self.take(4)?;
        let count = usize::try_from(self.number()?).ok()?;
        let (words, _) = self.take(count.checked_mul(8)?)?.as_chunks::<8>();
        let mut words = words.iter().map(|word| u64::from_be_bytes(*word));
        self.take(4)?;
        let mut set = 0;
        while let Some(run) = words.next() {
            set += (run & 1) * 64 * ((run >> 1) & 0xffff_ffff);
            for _ in 0..run >> 33 {
                set += u64::from(words.next()?.count_ones());
            }
        }
        Some(set)
    }
}

#[cfg(test)]
mod tests {
    use super::is_plain;

    #[test]
    fn git_takes_any_bits_below_the_type_of_a_repository_for_one() {
        let index = |mode: u32| {
            let mut index = [&b"DIRC"[..], &2_u32.to_be_bytes(), &1_u32.to_be_bytes()].concat();
            index.extend([0; 24]);
            index.extend(mode.to_be_bytes());
            index.extend([0; 12 + 20]);
            index.extend([0, 1, b'a', 0]);
            index.extend([0; 20]);
            index
        };
        assert!(is_plain(&index(0o100_644), 20));
        assert!(is_plain(&index(0o120_000), 20));
        assert!(!is_plain(&index(0o160_000), 20));
        assert!(!is_plain(&index(0o160_001), 20));
    }
}
