use std::{
    fmt::{self, Debug, Formatter},
    ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign},
};

use crate::lapiz_raw as raw;

/// Where Lapiz installs bindings: `Lapiz::Zenject::Location`.
///
/// Values are bit flags and combine with `|`.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Location(raw::LapizLocation);

impl Location {
    /// No binding.
    pub const NONE: Self = Self(raw::LAPIZ_LOCATION_NONE as _);
    /// The app context. Bindings here are visible in every container.
    pub const APP: Self = Self(raw::LAPIZ_LOCATION_APP as _);
    /// The main menu.
    pub const MENU: Self = Self(raw::LAPIZ_LOCATION_MENU as _);
    /// The standard (solo or party) gameplay player.
    pub const STANDARD_PLAYER: Self = Self(raw::LAPIZ_LOCATION_STANDARD_PLAYER as _);
    /// The campaign player.
    pub const CAMPAIGN_PLAYER: Self = Self(raw::LAPIZ_LOCATION_CAMPAIGN_PLAYER as _);
    /// The local multiplayer player.
    pub const MULTI: Self = Self(raw::LAPIZ_LOCATION_MULTI as _);
    /// The tutorial.
    pub const TUTORIAL: Self = Self(raw::LAPIZ_LOCATION_TUTORIAL as _);
    /// GameCore: level-wide state such as the current beatmap.
    pub const GAME_CORE: Self = Self(raw::LAPIZ_LOCATION_GAME_CORE as _);
    /// The multiplayer core.
    pub const MULTIPLAYER_CORE: Self = Self(raw::LAPIZ_LOCATION_MULTIPLAYER_CORE as _);
    /// Every connected player in multiplayer.
    pub const CONNECTED_PLAYER: Self = Self(raw::LAPIZ_LOCATION_CONNECTED_PLAYER as _);
    /// The local multiplayer player, spectating or not.
    pub const ALWAYS_MULTI_PLAYER: Self = Self(raw::LAPIZ_LOCATION_ALWAYS_MULTI_PLAYER as _);
    /// The local multiplayer player while spectating.
    pub const INACTIVE_MULTI_PLAYER: Self = Self(raw::LAPIZ_LOCATION_INACTIVE_MULTI_PLAYER as _);

    /// Any player: standard, campaign or multiplayer.
    pub const PLAYER: Self = Self::STANDARD_PLAYER.union(Self::CAMPAIGN_PLAYER).union(Self::MULTI);
    /// Any single-player player: standard, campaign or tutorial.
    pub const SINGLE_PLAYER: Self = Self::STANDARD_PLAYER.union(Self::CAMPAIGN_PLAYER).union(Self::TUTORIAL);

    const NAMED: [(&'static str, Self); 11] = [
        ("APP", Self::APP),
        ("MENU", Self::MENU),
        ("STANDARD_PLAYER", Self::STANDARD_PLAYER),
        ("CAMPAIGN_PLAYER", Self::CAMPAIGN_PLAYER),
        ("MULTI", Self::MULTI),
        ("TUTORIAL", Self::TUTORIAL),
        ("GAME_CORE", Self::GAME_CORE),
        ("MULTIPLAYER_CORE", Self::MULTIPLAYER_CORE),
        ("CONNECTED_PLAYER", Self::CONNECTED_PLAYER),
        ("ALWAYS_MULTI_PLAYER", Self::ALWAYS_MULTI_PLAYER),
        ("INACTIVE_MULTI_PLAYER", Self::INACTIVE_MULTI_PLAYER),
    ];

    /// Wraps raw bits without checking them.
    pub const fn from_bits_retain(bits: raw::LapizLocation) -> Self {
        Self(bits)
    }

    /// The raw bits.
    pub const fn bits(self) -> raw::LapizLocation {
        self.0
    }

    /// Both sets of flags.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The flags present in both.
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Whether every flag in `other` is set, like Lapiz's `HasFlag`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no flag is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl BitOr for Location {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl BitOrAssign for Location {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = self.union(rhs);
    }
}

impl BitAnd for Location {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        self.intersection(rhs)
    }
}

impl BitAndAssign for Location {
    fn bitand_assign(&mut self, rhs: Self) {
        *self = self.intersection(rhs);
    }
}

impl Debug for Location {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("Location(NONE)");
        }
        f.write_str("Location(")?;
        let mut rest = self.0;
        let mut first = true;
        for (name, flag) in Self::NAMED {
            if self.contains(flag) {
                if !first {
                    f.write_str(" | ")?;
                }
                f.write_str(name)?;
                rest &= !flag.0;
                first = false;
            }
        }
        if rest != 0 {
            if !first {
                f.write_str(" | ")?;
            }
            write!(f, "{rest:#x}")?;
        }
        f.write_str(")")
    }
}

#[cfg(test)]
mod tests {
    use super::Location;

    #[test]
    fn composites_match_lapiz() {
        assert_eq!(Location::PLAYER.bits(), 4 | 8 | 16);
        assert_eq!(Location::SINGLE_PLAYER.bits(), 4 | 8 | 32);
        assert!(Location::PLAYER.contains(Location::MULTI));
        assert!(!Location::PLAYER.contains(Location::TUTORIAL));
    }

    #[test]
    fn operators() {
        let mut location = Location::MENU | Location::APP;
        assert_eq!(location.bits(), 3);
        location &= Location::MENU;
        assert_eq!(location, Location::MENU);
    }

    #[test]
    fn debug_lists_flags() {
        assert_eq!(format!("{:?}", Location::NONE), "Location(NONE)");
        assert_eq!(format!("{:?}", Location::APP | Location::MENU), "Location(APP | MENU)");
        assert_eq!(format!("{:?}", Location::from_bits_retain(2 | 4096)), "Location(MENU | 0x1000)");
    }
}
