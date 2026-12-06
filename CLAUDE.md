# CLAUDE.md

Read **[AGENTS.md](AGENTS.md)** first — it is the canonical guide for this repository (architecture, build/test commands, strict Git workflow, legal/DMCA rules, and known rendering/streaming pitfalls).

## Quick Reference

- **Build & deploy runtime (always build from `src/`):**
  ```powershell
  cargo check --manifest-path src\Cargo.toml -p larp --features diagnostics
  cargo build --manifest-path src\Cargo.toml --release -p larp
  Copy-Item src\target\release\larp.exe bin\larp.exe -Force
  ```
- **Verify GUI script syntax:**
  ```powershell
  $t=$null; $e=$null; [System.Management.Automation.Language.Parser]::ParseFile('bin\gui.ps1',[ref]$t,[ref]$e)|Out-Null; if($e.Count){$e;exit 1}else{'OK'}
  ```
- **Non-negotiable rules:**
  1. **Never push directly to `main`** — always work on a PR/feature branch and wait for local in-game testing before merging.
  2. **Never commit copyrighted game files, proprietary upscaler DLLs, third-party game/publisher names, or personal paths.**
  3. **Always keep `src/` and `bin/larp.exe` in sync.**
  4. **Do not regress `pipeline/make.rs` (`drawn::late()` / `no-bake`), `dstorage.rs` throughput, or `[untested]` graphics presets** — see Section 5 of `AGENTS.md`.
