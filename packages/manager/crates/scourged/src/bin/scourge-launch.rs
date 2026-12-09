// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
fn main() {
    std::process::exit(scourge_cli::launch(
        std::env::args().skip(1).collect(),
    ));
}
