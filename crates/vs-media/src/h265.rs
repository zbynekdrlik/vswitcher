//! H.265 as the encoder gives it and as a file wants it. The encoder begins each unit with a start code (Annex B
//! of the standard), a file has the length there and the description of the stream once at its beginning.

use anyhow::{Context, ensure};

/// How much of its colour a picture keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// One value for four pixels (4:2:0).
    Quarter,
    /// One for each pixel (4:4:4).
    Full,
}

const VPS: u8 = 32;
const SPS: u8 = 33;
const PPS: u8 = 34;
/// The header of a unit, and the byte before the profile in an SPS of a stream without layers.
const BEFORE_PROFILE: usize = 3;
/// The profile, the tier, the level and what else says who can decode it.
const PROFILE: usize = 12;

/// The units of an access unit, without their start codes.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while let Some(code) = data.get(at..at + 3) {
        if code == [0, 0, 1] {
            starts.push(at + 3);
            at += 3;
        } else {
            at += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|start| start - 3);
    let ends: Vec<usize> = ends.chain([data.len()]).collect();
    let units = starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| &data[start..end]);
    // A unit ends with a bit that is set. Zeros after it belong to the next start code.
    let length = |unit: &[u8]| {
        unit.iter()
            .rposition(|&byte| byte != 0)
            .map_or(0, |last| last + 1)
    };
    units
        .map(|unit| &unit[..length(unit)])
        .filter(|unit| !unit.is_empty())
        .collect()
}

fn kind(unit: &[u8]) -> u8 {
    unit[0] >> 1 & 0x3f
}

/// The same access unit with a length before each of its units.
pub(crate) fn with_lengths(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    for unit in units(data) {
        out.extend((unit.len() as u32).to_be_bytes());
        out.extend(unit);
    }
    out
}

/// The description of the stream for the head of a file (`HEVCDecoderConfigurationRecord`, ISO/IEC 14496-15),
/// from its first picture, which has to be a key picture. The stream has 8 bits a value.
pub(crate) fn description(first: &[u8], colour: Colour) -> anyhow::Result<Vec<u8>> {
    let units = units(first);
    let of = |wanted| {
        let unit = units.iter().find(|unit| kind(unit) == wanted);
        unit.with_context(|| format!("the first picture has no unit of the kind {wanted}"))
    };
    let sets = [(VPS, of(VPS)?), (SPS, of(SPS)?), (PPS, of(PPS)?)];
    let sps = without_escapes(sets[1].1);
    let profile = sps.get(BEFORE_PROFILE..BEFORE_PROFILE + PROFILE);
    let layers = sps.get(2).map(|byte| byte >> 1 & 7);
    ensure!(layers == Some(0), "a stream with layers: {layers:?}");

    // In the last two bits. Those before a value are always set.
    let chroma = match colour {
        Colour::Quarter => 0b1111_1101,
        Colour::Full => 0b1111_1111,
    };
    let mut out = vec![1];
    out.extend(profile.context("its SPS is too short")?);
    // Nothing is known about slices that can be decoded at once: 4 bits set and 12 zeros, 6 set and 2 zeros.
    out.extend([0xf0, 0, 0xfc]);
    // 8 bits for brightness and colour, and no mean rate of the pictures.
    out.extend([chroma, 0xf8, 0xf8, 0, 0]);
    // One layer in time, which is nested, and lengths of 4 bytes.
    out.push(0b0000_1111);
    out.push(sets.len() as u8);
    for (kind, unit) in sets {
        out.push(kind);
        out.extend(1u16.to_be_bytes());
        out.extend((unit.len() as u16).to_be_bytes());
        out.extend(*unit);
    }
    Ok(out)
}

/// A unit never has a start code inside: where one would come out, there is a 3 after two zeros.
fn without_escapes(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &byte in unit {
        if zeros == 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_ends_where_the_next_begins() {
        // The second start code has four bytes, and before the third one are zeros that belong to nobody.
        let data = [
            0, 0, 1, 64, 1, 2, 0, 0, 0, 1, 66, 9, 0, 0, 0, 0, 1, 68, 5, 0, 7,
        ];
        let units = units(&data);
        assert_eq!(units, [&[64, 1, 2][..], &[66, 9], &[68, 5, 0, 7]]);
        assert_eq!([0, 1, 2].map(|n| kind(units[n])), [VPS, SPS, PPS]);
        let lengths = [
            0, 0, 0, 3, 64, 1, 2, 0, 0, 0, 2, 66, 9, 0, 0, 0, 4, 68, 5, 0, 7,
        ];
        assert_eq!(with_lengths(&data), lengths);
        assert_eq!(with_lengths(&[0, 0, 1, 0, 0, 1]), [0; 0], "nothing inside");
    }

    #[test]
    fn the_description_has_the_profile_and_the_three_units() {
        let vps = [64, 1, 12];
        // Its profile has two places where a 3 was put in.
        let sps = [
            66, 1, 1, 1, 0x60, 0, 0, 3, 0, 0x90, 0, 0, 3, 0, 0, 120, 0xa0,
        ];
        let pps = [68, 1, 0xc1];
        let first: Vec<u8> = [&vps[..], &sps, &pps, &[40, 1, 0xaf]]
            .iter()
            .flat_map(|unit| [&[0, 0, 1][..], *unit].concat())
            .collect();
        let head = [
            1,
            1,
            0x60,
            0,
            0,
            0,
            0x90,
            0,
            0,
            0,
            0,
            120,
            0xa0,
            0xf0,
            0,
            0xfc,
            0xfd,
            0xf8,
            0xf8,
            0,
            0,
            0b0000_1111,
            3,
        ];
        let units = [
            &[32, 0, 1, 0, 3][..],
            &vps,
            &[33, 0, 1, 0, 17],
            &sps,
            &[34, 0, 1, 0, 3],
            &pps,
        ];
        let whole = [&head[..], &units.concat()].concat();
        assert_eq!(description(&first, Colour::Quarter).unwrap(), whole);
        assert_eq!(description(&first, Colour::Full).unwrap()[16], 0xff);

        let error = |data: &[u8]| description(data, Colour::Full).unwrap_err().to_string();
        assert!(error(&first[..20]).contains("no unit of the kind 34"));
        let mut layers = first.clone();
        layers[11] = 3;
        assert!(error(&layers).contains("layers: Some(1)"));
        let short = [
            &[0, 0, 1][..],
            &vps,
            &[0, 0, 1],
            &sps[..9],
            &[0, 0, 1],
            &pps,
        ];
        assert!(error(&short.concat()).contains("too short"));
    }
}
