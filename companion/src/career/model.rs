//! What the profile holds (Swift: CareerProfile.swift's types). Saved types outlive the version that wrote them: a
//! field added later must be optional.

use serde::{Deserialize, Serialize};

/// The roles a competitive rank is for; `Open` is 6v6's (Swift: CareerRank.Role).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Tank,
    Damage,
    Support,
    Open,
}

impl Role {
    /// Swift's `allCases`, in its order.
    pub const ALL: [Role; 4] = [Role::Tank, Role::Damage, Role::Support, Role::Open];
}
