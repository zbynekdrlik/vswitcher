use vs_api::{ErrorCode, Warning};

/// What the operator reads when a command was not done.
pub(crate) fn refused(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotSupported => "Táto verzia to ešte nevie",
        ErrorCode::TransitionActive => "Prelínačka ešte beží",
        ErrorCode::NotStored => "Zmena sa neuložila na disk",
        ErrorCode::Unavailable => "vswitcher neodpovedá",
        _ => "Príkaz sa nepodaril",
    }
}

/// What the operator reads when a command was done, but something is wrong.
pub(crate) fn warned(warning: Warning) -> &'static str {
    match warning {
        Warning::NoSignal => "Zdroj v programe nemá obraz",
        Warning::Unknown => "Príkaz je hotový s upozornením",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_operator_is_told_why() {
        let texts = [
            refused(ErrorCode::NotSupported),
            refused(ErrorCode::TransitionActive),
            refused(ErrorCode::NotStored),
            refused(ErrorCode::Unavailable),
            refused(ErrorCode::BadRequest),
            warned(Warning::NoSignal),
            warned(Warning::Unknown),
        ];
        for (n, text) in texts.iter().enumerate() {
            assert!(!texts[..n].contains(text), "{text}");
        }
        assert_eq!(refused(ErrorCode::Unknown), refused(ErrorCode::BadRequest));
    }
}
