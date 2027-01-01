# Third-Party Notices

KadrJ is licensed under the GNU Affero General Public License v3.0 (`LICENSE`).
This project includes or links against the following third-party components and assets.

## Built-in Icon Assets

- `crates/kadrj-ui/assets/icons/settings.svg`: gear icon path derived from
  **Feather Icons** (MIT License) / **Lucide** (ISC License).

## Bundled Fonts

- **Liberation Serif** (`crates/kadrj-resizer/assets/fonts/LiberationSerif-Regular.ttf`,
  `LiberationSerif-Bold.ttf`) — SIL Open Font License 1.1 (https://github.com/liberationfonts/liberation-fonts).
  Embedded as compact TrueType subsets inside vector PDF signature stamps.

## Native & Runtime Libraries

- **PDFium** (`pdfium.dll` / `libpdfium.so`, loaded dynamically at runtime) —
  BSD-3-Clause / Apache-2.0 License (https://pdfium.googlesource.com/pdfium/).
- **libheif** (statically linked via `vcpkg` on Windows; system library on Linux) —
  LGPL-3.0-or-later (https://github.com/strukturag/libheif).
  - **dav1d** — BSD-2-Clause License.
  - **libde265** — LGPL-3.0-or-later.
- **libwebp** (via `webp` / `libwebp-sys`) — BSD-3-Clause License.

## Rust Crates

All direct and transitive Rust crate dependencies and their exact versions are recorded in `Cargo.lock`.
Key crates include `iced` (MIT), `image` (MIT OR Apache-2.0), `fast_image_resize` (MIT OR Apache-2.0),
`jpeg-encoder` (MIT OR Apache-2.0), `lopdf` (MIT), `pdfium-render` (MIT OR Apache-2.0),
`libheif-rs` (MIT), `rayon` (MIT OR Apache-2.0), `serde` / `serde_json` (MIT OR Apache-2.0),
`rust-i18n` (MIT), `directories` (MIT OR Apache-2.0), and `windows` (MIT OR Apache-2.0).