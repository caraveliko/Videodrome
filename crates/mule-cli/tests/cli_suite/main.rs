// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Laurent Geynet "Loulach"

//! Arnés unificado de pruebas de integración de `mule-cli`.

mod domain_commands_tests;
mod import_amule_tests;
mod make_link_tests;
mod rpc_and_profile_tests;
#[cfg(feature = "tui")]
mod tui_tests;
mod update_command_tests;
