// Copyright 2026 Tutitoos
// SPDX-License-Identifier: Apache-2.0
//! Agente VPN: binario fino sobre `atenea-one-core`.

fn main() -> std::process::ExitCode {
    if atenea_one_core::build_info::print_version("atenea-one-agent") {
        return std::process::ExitCode::SUCCESS;
    }
    atenea_one_core::run::main()
}

#[cfg(test)]
mod tests {
    #[test]
    fn agent_and_core_share_the_version() {
        assert_eq!(env!("CARGO_PKG_VERSION"), atenea_one_core::VERSION);
    }
}
