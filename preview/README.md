# Preview

Preview is a GTK4 and libadwaita image and PDF viewer for A5OS. It follows
the desktop appearance. Open a file from the desktop, drop it on a Preview
window, or pass local paths and file URIs to `a5os-preview`. Each document
opens in its own window, up to six windows at a time.

## Controls

| Action | Shortcut or gesture |
| --- | --- |
| Open a file | Ctrl+O |
| Zoom | Scroll over a detail to zoom there, or press + or − |
| Pan | Drag a zoomed image or use Ctrl+Arrow |
| Fit within the window | Ctrl+0 |
| Actual pixel size | Ctrl+1 or click the percentage |
| Rotate clockwise | Ctrl+R |
| Previous or next PDF page | Left or Right, Page Up or Page Down |
| Go to a PDF page | Ctrl+G or click the page count |
| Copy an area to the clipboard | Ctrl+C, then drag. Release to copy or press Escape to cancel |
| Crop or draw a red rectangle | C or M, then drag. Escape cancels the tool |
| Resize proportionally | Ctrl+E |
| Undo the last edit | Ctrl+Z |
| Recognize text locally | Ctrl+T |
| Export a PNG copy | Ctrl+Shift+S |
| Close the window | Ctrl+W |

PDF page turns keep the zoom level and start at the top of the new page.
In narrow windows, use the menu (F10) for Open File, Rotate and Fit to Window.

To copy, crop or mark without a mouse, activate the tool and press an arrow
key. The selection starts in the visible area. Arrows move it by one pixel,
Shift+Arrow resizes it and holding Ctrl increases the step to ten pixels.
Press Enter to apply or Escape to cancel.

Choose **Copy Area** in the header to paste part of a picture or PDF page
into another application. The selection uses the displayed document’s pixels
at their full resolution, regardless of zoom. Copying leaves the page and
undo history intact.

The menu contains the editing and text tools. Edits apply to the displayed
image or PDF page in memory. Preview prompts before discarding crops, markup
or resizing when closing or turning pages. A failed page turn keeps those
edits. Rotation resets when leaving a page.

Choose a new filename ending in `.png` when exporting. Preview refuses to
overwrite any existing file. Export uses the pixel dimensions in the header
and excludes source metadata. Zoom has no effect on the exported size.

## Formats and limits

- PNG, JPEG, GIF, WebP, TIFF, BMP, AVIF and HEIC/HEIF use ImageMagick 7.
  Animated and multi-image files show the first frame. Codec support depends
  on the installed ImageMagick delegates.
- Poppler renders one PDF page at a time with the long side at 2800 pixels.
  Password prompts and editing PDF structure are unsupported.
- Regular local files up to 512 MiB are accepted. Images are scaled down
  to fit 4096 × 4096. Very large inputs can still exceed decoder memory
  limits. External tools have a 30-second timeout and a 1.5 GiB address
  space limit. Decoding, pixel edits, OCR and export run off the GTK thread.
- Each of these tools runs in [a sandbox](src/sandbox.rs) with the system's
  programs and fonts, the one open file and nothing else. A damaged or hostile
  file therefore cannot reach your other files or the network. If Bubblewrap
  cannot start, Preview says so and opens nothing. A PDF that leaves out its
  fonts cannot use the ones you installed in your home folder.
- Text recognition uses Tesseract's default English model. Review the
  recognized text before copying it.

## Build and test

Use the A5OS apps workspace with GTK4, libadwaita and the shared UI crate.
Debian runtime packages include `bubblewrap`, `imagemagick`, `poppler-utils`, `tesseract-ocr`,
`tesseract-ocr-eng`, `coreutils` and `util-linux`. Tests use `python3-cairo` to
create a temporary two-page PDF. From the apps workspace, run

```sh
cargo build --locked -p a5os-preview
cargo test --locked -p a5os-preview
cargo clippy --locked -p a5os-preview --all-targets -- -D warnings
desktop-file-validate preview/data/org.a5os.Preview.desktop
```

For manual checks use an isolated graphical session with a temporary home,
private D-Bus and working file chooser portal. Try a test JPEG and a multi-page
PDF, including a file URI with spaces. Check the controls above in light and
dark appearances, export to a new path and verify the original is unchanged.
