//! Types shared by every crate. Keep this small.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Game {
    Poe1,
    Poe2,
}

impl Game {
    /// Both titles share a prefix, so only an exact match counts.
    pub fn from_window_title(title: &str) -> Option<Self> {
        match title {
            "Path of Exile" => Some(Self::Poe1),
            "Path of Exile 2" => Some(Self::Poe2),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Poe1 => "PoE1",
            Self::Poe2 => "PoE2",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Ko,
    En,
}

#[cfg(test)]
mod tests {
    use super::Game;

    #[test]
    fn title_must_match_exactly() {
        assert_eq!(Game::from_window_title("Path of Exile"), Some(Game::Poe1));
        assert_eq!(Game::from_window_title("Path of Exile 2"), Some(Game::Poe2));
        assert_eq!(Game::from_window_title("Path of Exile 2 - Wiki"), None);
        assert_eq!(Game::from_window_title("path of exile"), None);
    }
}
