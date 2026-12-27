//! The capsule's picture: cover, two lines of text and three buttons, on a transparent surface that lies over the glass.

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::look::Look;
use crate::media::{Button, Track};

/// The capsule's lengths, for one that is 48 px high.
const PAD: f32 = 8.0;
const ART: f32 = 32.0;
const BUTTON: f32 = 30.0;
const MAX_TEXT: f32 = 200.0;

const BUTTONS: [Button; 3] = [Button::Previous, Button::PlayPause, Button::Next];

pub struct Painter {
    d2d: ID2D1DeviceContext,
    swap: IDXGISwapChain1,
    comp: IDCompositionDevice,
    // (held: the picture goes with them)
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    write: IDWriteFactory,
    icons: HSTRING,
    cover: Option<ID2D1Bitmap1>,
    size: (u32, u32),
}

/// Where the text starts, from the left, in capsule lengths.
fn text_x() -> f32 {
    PAD + ART + 10.0
}

/// The button under a point `x` px from the capsule's left; `width` and `height` are the capsule's.
pub fn button_at(x: f32, width: f32, height: f32) -> Option<Button> {
    let unit = height / 48.0;
    let first = width - (PAD + 3.0 * BUTTON) * unit;
    let i = ((x - first) / (BUTTON * unit)).floor();
    (0.0..3.0).contains(&i).then(|| BUTTONS[i as usize])
}

pub fn enabled(t: &Track, b: Button) -> bool {
    match b {
        Button::Previous => t.can_previous,
        Button::PlayPause => t.can_toggle,
        Button::Next => t.can_next,
    }
}

impl Painter {
    pub fn new(hwnd: HWND) -> Result<Painter> {
        unsafe {
            let mut d3d: Option<ID3D11Device> = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None)?;
            let dxgi: IDXGIDevice = d3d.ok_or_else(windows::core::Error::empty)?.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 1,
                Height: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&dxgi, &desc, None)?;
            let d2d = D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            // The glass is a second target of the same window, behind this one (`topmost` is false there).
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            // Windows 10 has the same symbols under the older name.
            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let (mut at, mut has) = (0, BOOL(0));
            if let Some(f) = fonts {
                f.FindFamilyName(w!("Segoe Fluent Icons"), &mut at, &mut has)?;
            }
            let icons = HSTRING::from(if has.as_bool() { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
            Ok(Painter { d2d, swap, comp, _target: target, _visual: visual, write, icons, cover: None, size: (1, 1) })
        }
    }

    /// Takes the cover's file; one that is no picture leaves the note symbol.
    pub fn set_cover(&mut self, file: &[u8]) {
        self.cover = self.decode(file).ok();
    }

    fn decode(&self, file: &[u8]) -> Result<ID2D1Bitmap1> {
        const SIDE: u32 = 128;
        unsafe {
            let stream = SHCreateMemStream(Some(file)).ok_or_else(windows::core::Error::empty)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            // The middle square, not stretched (a video's picture is wide).
            let side = w.min(h).max(1);
            let clip = wic.CreateBitmapClipper()?;
            clip.Initialize(&frame, &WICRect { X: ((w - side.min(w)) / 2) as i32, Y: ((h - side.min(h)) / 2) as i32, Width: side as i32, Height: side as i32 })?;
            let scaled = wic.CreateBitmapScaler()?;
            scaled.Initialize(&clip, SIDE, SIDE, WICBitmapInterpolationModeFant)?;
            let pixels = wic.CreateFormatConverter()?;
            pixels.Initialize(&scaled, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            self.d2d.CreateBitmapFromWicBitmap(&pixels, None)
        }
    }

    fn line(&self, text: &str, font: &HSTRING, bold: bool, size: f32, width: f32, height: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let format = self.write.CreateTextFormat(font, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let dots = self.write.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            self.write.CreateTextLayout(&wide, &format, width.max(0.0), height)
        }
    }

    fn lines(&self, t: &Track, look: &Look, width: f32, unit: f32) -> Result<(IDWriteTextLayout, Option<IDWriteTextLayout>)> {
        let font = HSTRING::from(&look.font);
        let size = unit * look.text;
        let title = self.line(&t.title, &font, true, 12.0 * size, width, 16.0 * size)?;
        let artist = if t.artist.is_empty() { None } else { Some(self.line(&t.artist, &font, false, 11.0 * size, width, 15.0 * size)?) };
        Ok((title, artist))
    }

    /// How wide the capsule wants to be for this track, `height` px high.
    pub fn wanted_width(&self, t: &Track, look: &Look, height: f32) -> f32 {
        let unit = height / 48.0;
        let text = self.lines(t, look, 10_000.0, unit).map_or(0.0, |(title, artist)| measure(&title).max(artist.as_ref().map_or(0.0, measure)));
        ((text_x() + 6.0 + PAD + 3.0 * BUTTON) * unit + text.min(MAX_TEXT * unit * look.text)).ceil() + 1.0
    }

    /// Draws everything. `ink` is the text's colour, `fill` the capsule's own (none over the glass).
    pub fn paint(&mut self, t: &Track, look: &Look, (width, height): (u32, u32), ink: [f32; 4], fill: Option<[f32; 4]>, hover: Option<Button>) -> Result<()> {
        unsafe {
            if self.size != (width, height) {
                self.d2d.SetTarget(None);
                self.swap.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.size = (width, height);
            }
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target = self.d2d.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d.SetTarget(&target);
            self.d2d.BeginDraw();
            let drawn = self.content(t, look, width as f32, height as f32, ink, fill, hover);
            let ended = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None);
            drawn.and(ended)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            self.comp.Commit()
        }
    }

    unsafe fn content(&self, t: &Track, look: &Look, width: f32, height: f32, ink: [f32; 4], fill: Option<[f32; 4]>, hover: Option<Button>) -> Result<()> {
        let d = &self.d2d;
        let unit = height / 48.0;
        let faded = |a: f32| [ink[0], ink[1], ink[2], ink[3] * a];
        unsafe {
            d.Clear(None);
            if let Some(c) = fill {
                let r = height / 2.0;
                d.FillRoundedRectangle(&rounded(0.0, 0.0, width, height, r), &self.brush(c)?);
            }
            let top = (height - ART * unit) / 2.0;
            let art = rounded(PAD * unit, top, ART * unit, ART * unit, 7.0 * unit);
            match &self.cover {
                Some(cover) => {
                    // The picture's 128 px laid over the square; the brush gives it round corners.
                    let k = ART * unit / 128.0;
                    let place = Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: art.rect.left, M32: art.rect.top };
                    let brush = d.CreateBitmapBrush(cover, None, Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: place }))?;
                    d.FillRoundedRectangle(&art, &brush);
                }
                None => {
                    d.FillRoundedRectangle(&art, &self.brush(faded(0.12))?);
                    self.symbol("\u{E8D6}", 16.0 * unit, art.rect, faded(0.8))?;
                }
            }
            let buttons = width - (PAD + 3.0 * BUTTON) * unit;
            let x = text_x() * unit;
            let (title, artist) = self.lines(t, look, buttons - x - 6.0 * unit, unit)?;
            let size = unit * look.text;
            let tall = if artist.is_some() { 31.0 * size } else { 16.0 * size };
            let y = (height - tall) / 2.0;
            d.DrawTextLayout(Vector2 { X: x, Y: y }, &title, &self.brush(ink)?, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            if let Some(artist) = &artist {
                d.DrawTextLayout(Vector2 { X: x, Y: y + 16.0 * size }, artist, &self.brush(faded(0.7))?, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
            }
            for (i, b) in BUTTONS.into_iter().enumerate() {
                let left = buttons + i as f32 * BUTTON * unit;
                let on = enabled(t, b);
                if on && hover == Some(b) {
                    let r = (BUTTON - 2.0) * unit;
                    d.FillRoundedRectangle(&rounded(left + unit, (height - r) / 2.0, r, r, r / 2.0), &self.brush(faded(0.14))?);
                }
                let glyph = match b {
                    Button::Previous => "\u{E892}",
                    Button::PlayPause if t.playing => "\u{E769}",
                    Button::PlayPause => "\u{E768}",
                    Button::Next => "\u{E893}",
                };
                let color = match (on, b) {
                    (false, _) => faded(0.35),
                    (true, Button::PlayPause) => look.accent,
                    _ => ink,
                };
                self.symbol(glyph, 14.0 * unit, D2D_RECT_F { left, top: 0.0, right: left + BUTTON * unit, bottom: height }, color)?;
            }
        }
        Ok(())
    }

    fn brush(&self, c: [f32; 4]) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.d2d.CreateSolidColorBrush(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }, None) }
    }

    unsafe fn symbol(&self, glyph: &str, size: f32, at: D2D_RECT_F, color: [f32; 4]) -> Result<()> {
        unsafe {
            let layout = self.line(glyph, &self.icons, false, size, at.right - at.left, at.bottom - at.top)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            self.d2d.DrawTextLayout(Vector2 { X: at.left, Y: at.top }, &layout, &self.brush(color)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        Ok(())
    }
}

fn measure(layout: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut m) }.is_ok() { m.widthIncludingTrailingWhitespace } else { 0.0 }
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: r, radiusY: r }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_finds_its_button() {
        // 300 px wide, 48 high: the buttons fill 202 to 292
        assert_eq!(button_at(201.0, 300.0, 48.0), None);
        assert_eq!(button_at(203.0, 300.0, 48.0), Some(Button::Previous));
        assert_eq!(button_at(247.0, 300.0, 48.0), Some(Button::PlayPause));
        assert_eq!(button_at(291.0, 300.0, 48.0), Some(Button::Next));
        assert_eq!(button_at(295.0, 300.0, 48.0), None);
        assert_eq!(button_at(494.0, 600.0, 96.0), Some(Button::PlayPause), "twice the size");
    }
}
