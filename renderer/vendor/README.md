# Patched crates

Cargo uses these copies through `[patch.crates-io]` in `../Cargo.toml`.

- `blitz-dom` 0.3.0-beta.6: `query_container_size` returns the element's laid-out content box, `resolve_settled` re-styles until container sizes stop changing and fills `subgrid` tracks from the parent grid, and the container-query and subgrid prefs are on.
- `stylo` 0.24.0: the servo build parses `@container` rules and the `cq*` units when `layout.css.container-queries.enabled` is set.
