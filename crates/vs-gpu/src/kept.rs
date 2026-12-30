use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use ash::vk;
use card_compute::{Kit, Mapped};

use crate::card::Card;
use crate::layer;
use crate::{Decoded, Enlarger, Error, Picture, PictureMut, Size};

/// The way in for the decoded pictures. Clones lead to the same places, one for every thread that has
/// pictures.
#[derive(Clone)]
pub struct Inputs {
    places: Arc<Places>,
}

/// A decoded picture in a place where the card can read it. It stays there until the last clone is
/// dropped, however long that takes: a camera that stopped shows its last picture.
#[derive(Clone)]
pub struct Kept(Arc<Lease>);

pub(crate) struct Places {
    pub(crate) size: Size,
    free: Mutex<Vec<Place>>,
    /// Where the free places for layers start in the card's buffer for them.
    rooms: Mutex<Vec<u64>>,
    /// The card that sees the places. None when there is no card.
    home: Option<Arc<Home>>,
}

/// An open card with its buffers.
pub(crate) struct Home {
    pub(crate) card: Arc<Card>,
    /// For the decoded pictures.
    pub(crate) buffer: vk::Buffer,
    /// For the layers. Always there, because the shaders need one.
    pub(crate) layers: vk::Buffer,
    /// The buffers and their memory.
    _kit: Kit,
}

struct Lease {
    /// None only while the lease is dropped.
    place: Option<Place>,
    places: Arc<Places>,
}

struct Place {
    /// Where it is in the card's buffer.
    offset: u64,
    bytes: Bytes,
}

enum Bytes {
    Card(Mapped),
    Own(Box<[u8]>),
}

impl Inputs {
    /// Places without a card, for [`cpu::mix`](crate::cpu::mix) alone.
    pub fn without_card(size: Size, pictures: usize) -> Result<Self, Error> {
        if pictures == 0 {
            return Err(Error::NothingToOpen);
        }
        size.check(size.bytes())?;
        let own = || Bytes::Own(vec![0; size.bytes()].into());
        Ok(Self::new(size, (0..pictures).map(|_| own()), 0, None))
    }

    pub(crate) fn on_card(
        card: Arc<Card>,
        size: Size,
        pictures: usize,
        layers: usize,
    ) -> Result<(Self, Arc<Home>), Error> {
        let bytes = size.bytes();
        let layers = layers.min(fitting(card.can_bind(), size));
        let for_layers = layer::bytes(size) * layers.max(1);
        let usage = vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST;
        let mut kit = card.kit();
        let (buffer, mapped) = kit.system_buffer(bytes * pictures, usage)?;
        let pieces = mapped.pieces(bytes);
        let usage = vk::BufferUsageFlags::STORAGE_BUFFER;
        let of_layers = kit.card_buffer(for_layers, usage)?;
        let home = Arc::new(Home {
            card,
            buffer,
            layers: of_layers,
            _kit: kit,
        });
        let places = pieces.into_iter().map(Bytes::Card);
        let inputs = Self::new(size, places, layers, Some(Arc::clone(&home)));
        Ok((inputs, home))
    }

    fn new(
        size: Size,
        places: impl Iterator<Item = Bytes>,
        layers: usize,
        home: Option<Arc<Home>>,
    ) -> Self {
        let rooms = (0..layers).map(|n| (n * layer::bytes(size)) as u64);
        let places = places.enumerate().map(|(i, bytes)| Place {
            offset: (i * size.bytes()) as u64,
            bytes,
        });
        Self {
            places: Arc::new(Places {
                size,
                free: Mutex::new(places.collect()),
                rooms: Mutex::new(rooms.collect()),
                home,
            }),
        }
    }

    /// Closes the places, and with them the card, when nobody else has a picture in them any more. Whoever
    /// drops the last one closes the card, which takes a while, so a thread with time should wait here.
    /// It looks again and again after `every`.
    pub fn close_when_last(self, every: Duration) {
        while Arc::strong_count(&self.places) > 1 {
            thread::sleep(every);
        }
    }

    pub(crate) fn home(&self) -> Option<&Arc<Home>> {
        self.places.home()
    }

    pub(crate) fn places(&self) -> &Arc<Places> {
        &self.places
    }

    pub(crate) fn size(&self) -> Size {
        self.places.size
    }

    /// Whether the picture was kept here, and not for a card that was open before.
    pub fn has(&self, picture: &Kept) -> bool {
        Arc::ptr_eq(&self.places, &picture.0.places)
    }

    /// Copies a picture into a free place.
    pub fn keep<'a>(&self, picture: impl Into<Decoded<'a>>) -> Result<Kept, Error> {
        let (picture, size) = (picture.into(), self.size());
        self.fill(picture, |into| {
            into.take(size, picture);
            Ok(())
        })
    }

    /// The same with a picture that is made so many percent large. Its edges are cut off. The card does it, and
    /// this waits for it a little. When the card does not get on, the processor does it.
    pub fn keep_enlarged<'a>(
        &self,
        picture: impl Into<Decoded<'a>>,
        percent: u32,
        enlarger: &mut Enlarger,
    ) -> Result<Kept, Error> {
        let picture = picture.into();
        if percent <= 100 {
            enlarger.prepare(self);
            return self.keep(picture);
        }
        if let Some(kept) = enlarger.keep_by_card(self, picture, percent)? {
            return Ok(kept);
        }
        let size = self.size();
        self.fill(picture, |into| {
            enlarger.enlarge(size, percent, picture, into)
        })
    }

    /// Lets something write into a free place for this picture.
    fn fill(
        &self,
        picture: Decoded,
        write: impl FnOnce(&mut PictureMut) -> Result<(), Error>,
    ) -> Result<Kept, Error> {
        let places = &self.places;
        if !picture.fills(places.size) {
            return Err(Error::WrongPlanes(places.size));
        }
        // From now on the lease gives the place back, also when it is not written.
        let mut lease = Lease {
            place: Some(places.free().pop().ok_or(Error::Full)?),
            places: Arc::clone(places),
        };
        let place = lease.place.as_mut().expect("it was put there just now");
        let bytes = match &mut place.bytes {
            Bytes::Own(bytes) => bytes,
            // SAFETY: the card is open as long as the places are. It uses only leased places, and holds
            // their leases until it is done, so it does not use a free one.
            Bytes::Card(mapped) => unsafe { mapped.bytes_mut() },
        };
        write(&mut places.size.split_mut(bytes)?)?;
        Ok(Kept(Arc::new(lease)))
    }
}

impl Places {
    fn free(&self) -> MutexGuard<'_, Vec<Place>> {
        held(&self.free)
    }

    pub(crate) fn rooms(&self) -> MutexGuard<'_, Vec<u64>> {
        held(&self.rooms)
    }

    pub(crate) fn home(&self) -> Option<&Arc<Home>> {
        self.home.as_ref()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.places.free().extend(self.place.take());
    }
}

impl Kept {
    pub fn picture(&self) -> Picture<'_> {
        let bytes = match &self.place().bytes {
            Bytes::Own(bytes) => bytes,
            // SAFETY: the card is open as long as the places are, and it only reads here: a picture that it
            // makes larger is given out when that is done.
            Bytes::Card(mapped) => unsafe { mapped.bytes() },
        };
        self.size().split(bytes).expect("a place fits a picture")
    }

    pub fn size(&self) -> Size {
        self.0.places.size
    }

    /// Where the picture is in the buffer of `home`, if it was kept for that card.
    pub(crate) fn offset_on(&self, home: &Arc<Home>) -> Result<u64, Error> {
        match &self.0.places.home {
            Some(own) if Arc::ptr_eq(own, home) => Ok(self.place().offset),
            _ => Err(Error::OtherCard),
        }
    }

    fn place(&self) -> &Place {
        self.0
            .place
            .as_ref()
            .expect("only a dropped lease has none")
    }
}

impl fmt::Debug for Kept {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Kept({} at {})", self.size(), self.place().offset)
    }
}

/// Takes a lock whose content is whole at any moment, also when somebody panicked with it.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many layers fit into the one buffer that a card can give to a shader. The Vulkan on the processor of
/// Ubuntu 24.04 has room for 16 in full HD.
fn fitting(can_bind: usize, size: Size) -> usize {
    can_bind / layer::bytes(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_layers_as_fit_into_a_buffer() {
        // The least that Vulkan promises, what Ubuntu 24.04 has, and what NVIDIA has.
        let of = |megabytes: usize| fitting(megabytes << 20, Size::FULL_HD);
        assert_eq!([of(128), of(4096)], [16, 517]);
        assert_eq!(fitting(layer::bytes(Size::FULL_HD) - 1, Size::FULL_HD), 0);
    }
}
