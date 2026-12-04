# Vendored patches

- `xattr` 0.2.3 — pulled in by `gpui` → `gpui_http_client` → `zed-async-tar`.
  It references `libc::ENOATTR`, which current `libc` no longer exports on
  Linux. The only change is in `src/sys/mod.rs` (use `ENODATA` on Linux).
  Remove this patch once `gpui` depends on `xattr` ≥ 1.0.
