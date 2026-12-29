use card_share::vulkan::CardError;

use crate::Size;

/// Why there is no picture from the card.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// There is no card, or it cannot do what was asked.
    #[error("{0}")]
    Card(card_compute::Error),
    #[error("the card cannot work with pictures of {0}")]
    UnusableSize(Size),
    #[error("there must be a place for at least one picture and one slot")]
    NothingToOpen,

    #[error("the planes are not those of a picture of {0}")]
    WrongPlanes(Size),
    #[error("the pixels are not those of a picture of {0}")]
    WrongPixels(Size),
    #[error("a scene does not fit its view")]
    WrongScene,
    /// More pictures wait or are shown than was planned for.
    #[error("all places for pictures are taken")]
    Full,
    #[error("the pictures are not on a card")]
    WithoutCard,
    #[error("the picture was not kept for this card")]
    OtherCard,
    #[error("there is too much over one picture")]
    TooManyLayers,
    #[error("the card cannot share pictures with other programs")]
    CannotShare,
    #[error("the card cannot open pictures of other programs")]
    CannotOpen,
    #[error("{0}")]
    Sharing(Box<CardError>),
    #[error("slot {slot} was not rendered, or a later one took its place")]
    NotRendered { slot: u64 },

    /// The card still works on the slot that had this place before.
    #[error("the card is not done with the place that slot {slot} needs")]
    Busy { slot: u64 },
    /// The slot stays on the card, so a later [`finish`](crate::Renderer::finish) can still get it.
    #[error("the card did not finish slot {slot} in time")]
    TimedOut { slot: u64 },
    #[error("the card did not finish its work in time")]
    Late,
    /// It takes new work of this kind only when it is done with the old.
    #[error("the card still works on what is not needed any more")]
    Hanging,
    /// Nothing works any more until the card is opened again.
    #[error("the card is lost")]
    Lost,
}

impl From<card_compute::Error> for Error {
    fn from(error: card_compute::Error) -> Self {
        match error {
            card_compute::Error::Late => Self::Late,
            card_compute::Error::Lost => Self::Lost,
            other => Self::Card(other),
        }
    }
}

impl From<CardError> for Error {
    fn from(error: CardError) -> Self {
        Self::Sharing(Box::new(error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_and_a_lost_card_are_told_apart() {
        use card_compute::Error as Of;
        assert!(matches!(Of::Late.into(), Error::Late));
        assert!(matches!(Of::Lost.into(), Error::Lost));
        let other = Error::from(Of::NoMemoryType);
        assert!(matches!(other, Error::Card(Of::NoMemoryType)));
        assert_eq!(other.to_string(), Of::NoMemoryType.to_string());
    }
}
