//! The pictures of an NDI source, and its sound when it is listened to.

use anyhow::{Context, bail};
use av_ndi::ndi::{Held, HeldVideo, RecvColor};
use vs_gpu::{Error, Form, Layer, Layers};
use vs_level::Sound;

use super::{Fed, Feed, TURN};
use crate::ndi::{Library, Source, size, stamp};

pub(crate) struct Ndi {
    library: Library,
    /// With the address it was looked for with.
    open: Option<(String, Source)>,
    is_transparent: bool,
    is_heard: bool,
}

impl Ndi {
    pub fn new(library: Library) -> Self {
        Self {
            library,
            open: None,
            is_transparent: true,
            is_heard: false,
        }
    }
}

impl Feed for Ndi {
    /// The address is the name of the source or a part of it.
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>> {
        if (self.open.as_ref()).is_none_or(|(sought, _)| sought != address) {
            // The old one goes first.
            self.open = None;
            let whose = "over the cameras";
            let source = Source::find(self.library, whose, address, RecvColor::BgrxBgra)?;
            self.open = Some((address.to_owned(), source));
        }
        let Some((_, source)) = &mut self.open else {
            return Ok(None);
        };
        let came = if self.is_heard {
            source.next_with_sound(TURN)?
        } else {
            source.next(TURN)?.map(Held::Video)
        };
        let video = match came {
            Some(Held::Video(video)) => video,
            Some(Held::Audio(audio)) => {
                let (rate, channels) = (audio.sample_rate, audio.channels);
                let sound = Sound::of(rate, channels, &audio.interleaved_f32);
                return Ok(Some(Fed::Sound(sound)));
            }
            None => return Ok(None),
        };
        let stamp = stamp(&video)?;
        let layer = layer(&video, self.is_transparent, layers)?;
        Ok(layer.map(|layer| Fed::Picture(layer, stamp)))
    }

    fn be_transparent(&mut self, is_it: bool) {
        self.is_transparent = is_it;
    }

    fn be_heard(&mut self, is_it: bool) {
        self.is_heard = is_it;
    }

    fn leave(&mut self) {
        self.open = None;
    }
}

/// `None` when the card is too busy for this one. The next one is there soon, and to look for the source anew
/// would take much longer.
fn layer(
    video: &HeldVideo,
    is_transparent: bool,
    layers: &mut Layers,
) -> anyhow::Result<Option<Layer>> {
    let form = form(video.fourcc().to_le_bytes(), is_transparent)?;
    let size = size(video);
    match layers.make(size, form, video.stride() as usize, video.data()) {
        Err(Error::Late) => Ok(None),
        made => Ok(Some(made.with_context(|| format!("a picture of {size}"))?)),
    }
}

/// Without transparency the colours are taken as they are, also where the picture says that it covers nothing.
fn form(kind: [u8; 4], is_transparent: bool) -> anyhow::Result<Form> {
    match &kind {
        b"BGRA" if is_transparent => Ok(Form::BgraStraight),
        b"BGRA" | b"BGRX" => Ok(Form::Bgrx),
        other => bail!("pictures of the kind {}", other.escape_ascii()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_covers_everything_when_it_is_not_to_be_transparent() {
        let forms = |kind: &[u8; 4]| [true, false].map(|is_it| form(*kind, is_it).ok());
        assert_eq!(forms(b"BGRA"), [Some(Form::BgraStraight), Some(Form::Bgrx)]);
        // This one has nothing that could say what it covers.
        assert_eq!(forms(b"BGRX"), [Some(Form::Bgrx); 2]);
        let why = form(*b"UYVY", false).unwrap_err().to_string();
        assert_eq!(why, "pictures of the kind UYVY");
    }
}
