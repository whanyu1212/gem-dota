//! Configuration and layer selection for world-state reconstruction.

use std::fmt;
use std::ops::{BitOr, BitOrAssign};

/// Bitmask of world-state layers tracked by [`super::StateIndex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StateLayers(u32);

impl StateLayers {
    /// Empty layer set.
    pub const EMPTY: Self = Self(0);
    /// Canonical player heroes (economy, vitals, position, life state, ability levels, visibility).
    pub const HEROES: Self = Self(1 << 0);
    /// Active observer and sentry wards.
    pub const WARDS: Self = Self(1 << 1);
    /// Active map runes.
    pub const RUNES: Self = Self(1 << 2);
    /// Sampled team couriers.
    pub const COURIERS: Self = Self(1 << 3);
    /// Map buildings, including observed destruction and outpost team changes.
    pub const BUILDINGS: Self = Self(1 << 4);
    /// Living summons, hero copies and converted units.
    pub const UNITS: Self = Self(1 << 5);
    /// Explicitly selected living lane and siege creeps.
    pub const CREEPS: Self = Self(1 << 6);
    /// Observed projectile messages and linear flight intervals.
    pub const PROJECTILES: Self = Self(1 << 7);
    /// Default layer set enabled by `state=True`.
    pub const DEFAULT: Self = Self(
        Self::HEROES.0
            | Self::WARDS.0
            | Self::RUNES.0
            | Self::COURIERS.0
            | Self::BUILDINGS.0
            | Self::UNITS.0,
    );
    /// Every layer currently implemented by the world-state index.
    pub const ALL: Self = Self::DEFAULT.union(Self::CREEPS).union(Self::PROJECTILES);

    /// Returns `true` when no layers are enabled.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` when every bit in `other` is enabled in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the union of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Parses one canonical layer name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "heroes" => Some(Self::HEROES),
            "wards" => Some(Self::WARDS),
            "runes" => Some(Self::RUNES),
            "creeps" => Some(Self::CREEPS),
            "projectiles" => Some(Self::PROJECTILES),
            "units" => Some(Self::UNITS),
            "buildings" => Some(Self::BUILDINGS),
            "couriers" => Some(Self::COURIERS),
            _ => None,
        }
    }

    /// Returns canonical names for all enabled layers in deterministic order.
    #[must_use]
    pub fn names(self) -> Vec<&'static str> {
        let mut out = Vec::with_capacity(8);
        if self.contains(Self::HEROES) {
            out.push("heroes");
        }
        if self.contains(Self::WARDS) {
            out.push("wards");
        }
        if self.contains(Self::RUNES) {
            out.push("runes");
        }
        if self.contains(Self::COURIERS) {
            out.push("couriers");
        }
        if self.contains(Self::BUILDINGS) {
            out.push("buildings");
        }
        if self.contains(Self::UNITS) {
            out.push("units");
        }
        if self.contains(Self::CREEPS) {
            out.push("creeps");
        }
        if self.contains(Self::PROJECTILES) {
            out.push("projectiles");
        }
        out
    }

    /// Returns the raw bit representation.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }
}

impl BitOr for StateLayers {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOrAssign for StateLayers {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Failure constructing a [`StateConfig`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateConfigError {
    EmptyLayers,
    InvalidMovementRate,
    MissingMovementLayer,
    MissingProjectiles,
    MissingHeroes,
    UnknownLayer(String),
}

impl fmt::Display for StateConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMovementRate => f.write_str("movement_hz must be an integer from 5 to 30"),
            Self::MissingMovementLayer => f.write_str("movement_hz requires heroes or couriers"),
            Self::MissingHeroes => f.write_str("capture_vitals requires heroes"),
            Self::MissingProjectiles => f.write_str("estimate_tracking requires projectiles"),
            Self::EmptyLayers => f.write_str("state layers cannot be empty"),
            Self::UnknownLayer(name) => write!(
                f,
                "unknown state layer {name:?}; expected one of: heroes, wards, runes, couriers, buildings, units, creeps, projectiles"
            ),
        }
    }
}

impl std::error::Error for StateConfigError {}

/// Controls which world-state layers are indexed during a parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateConfig {
    pub layers: StateLayers,
    movement_hz: Option<u8>,
    estimate_tracking: bool,
    capture_vitals: bool,
}

impl Default for StateConfig {
    fn default() -> Self {
        Self {
            layers: StateLayers::DEFAULT,
            movement_hz: None,
            estimate_tracking: false,
            capture_vitals: false,
        }
    }
}

impl StateConfig {
    /// Returns the default world-state configuration (excludes creeps and projectiles).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and constructs a configuration from layer bitflags.
    ///
    /// # Errors
    /// Returns [`StateConfigError::EmptyLayers`] when no layers are enabled.
    pub fn try_new(layers: StateLayers) -> Result<Self, StateConfigError> {
        if layers.is_empty() {
            return Err(StateConfigError::EmptyLayers);
        }
        Ok(Self {
            layers,
            movement_hz: None,
            estimate_tracking: false,
            capture_vitals: false,
        })
    }

    /// Collect explicitly written enemy vitals for team queries.
    ///
    /// # Errors
    /// Returns [`StateConfigError::MissingHeroes`] without the heroes layer.
    pub fn with_vitals(mut self) -> Result<Self, StateConfigError> {
        if !self.layers.contains(StateLayers::HEROES) {
            return Err(StateConfigError::MissingHeroes);
        }
        self.capture_vitals = true;
        Ok(self)
    }

    /// Whether the caller opted into enemy vitals collection.
    #[must_use]
    pub const fn capture_vitals(self) -> bool {
        self.capture_vitals && self.layers.contains(StateLayers::HEROES)
    }

    /// Enable fixed-target tracking estimates separately from observations.
    ///
    /// # Errors
    /// Requires the projectiles layer.
    pub fn with_tracking_estimates(mut self) -> Result<Self, StateConfigError> {
        if !self.layers.contains(StateLayers::PROJECTILES) {
            return Err(StateConfigError::MissingProjectiles);
        }
        self.estimate_tracking = true;
        Ok(self)
    }

    /// Whether the caller explicitly requested tracking estimates.
    #[must_use]
    pub const fn estimate_tracking(self) -> bool {
        self.estimate_tracking
    }

    /// Add causal position samples to the enabled mobile layers.
    ///
    /// # Errors
    /// Requires heroes or couriers and an integer rate of 5 through 30 Hz.
    pub fn with_movement(mut self, hz: u8) -> Result<Self, StateConfigError> {
        if !(5..=30).contains(&hz) {
            return Err(StateConfigError::InvalidMovementRate);
        }
        if !self.layers.contains(StateLayers::HEROES)
            && !self.layers.contains(StateLayers::COURIERS)
        {
            return Err(StateConfigError::MissingMovementLayer);
        }
        self.movement_hz = Some(hz);
        Ok(self)
    }

    /// Requested movement rate, independent of the ordinary snapshot cadence.
    #[must_use]
    pub const fn movement_hz(self) -> Option<u8> {
        self.movement_hz
    }

    /// Parses and validates layer names into a [`StateConfig`].
    ///
    /// # Errors
    /// Returns [`StateConfigError`] if no layers are provided or any layer name is unknown.
    pub fn try_from_layer_names<I, S>(names: I) -> Result<Self, StateConfigError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut layers = StateLayers::EMPTY;
        for name in names {
            let text = name.as_ref();
            let layer = StateLayers::from_name(text)
                .ok_or_else(|| StateConfigError::UnknownLayer(text.to_owned()))?;
            layers |= layer;
        }
        Self::try_new(layers)
    }
}
