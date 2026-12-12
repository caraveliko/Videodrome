// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach" & Antigravity

pub mod indexers;
pub mod library;
pub mod releases;
pub mod subtitles;

pub use self::indexers::*;
pub use self::library::*;
pub use self::releases::*;
pub use self::subtitles::*;

#[cfg(test)]
mod tests;
