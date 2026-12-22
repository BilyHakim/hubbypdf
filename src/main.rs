#![windows_subsystem = "windows"]

mod canvas;
mod changelog;
mod chrome;
mod drawing;
mod forms;
mod page_picker;
mod pdf;
mod recent;
mod scrollbar;
mod update;

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ffi::OsString,
    ops::Range,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use canvas::{Canvas, Preview, Scene};
use chrome::{Label, Language, Message};
use drawing::{COLORS, SHAPES};
use image::{DynamicImage, ImageReader};
use pdf::{Document, Mark, Point, Result};
use pdfium_render::prelude::{PdfColor, Pdfium};
use recent::RecentPdfs;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Dwm::*, Gdi::*},
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_CENTERIMAGE},
        UI::{
            Controls::{
                DRAWITEMSTRUCT, Dialogs::*, EM_SETCUEBANNER, EM_SETLIMITTEXT, SetScrollInfo,
            },
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DragFinish, DragQueryFileW, HDROP},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, PWSTR, w},
};

const OPEN: u16 = 101;
const SAVE: u16 = 102;
const EXIT: u16 = 103;
const PREVIOUS: u16 = 110;
const NEXT: u16 = 111;
const ZOOM_OUT: u16 = 112;
const ZOOM_IN: u16 = 113;
const FIT: u16 = 114;
const FIT_WIDTH: u16 = 115;
const READ: u16 = 120;
const TEXT: u16 = 121;
const HIGHLIGHT: u16 = 122;
const SKETCH: u16 = 123;
const SIGN: u16 = 124;
const PNG: u16 = 125;
const UNDO: u16 = 126;
const ERASE: u16 = 127;
const SHAPE: u16 = 128;
const ZOOM_PICKER: u16 = 130;
const THEME: u16 = 131;
const MENU_FILE: u16 = 140;
const MENU_VIEW: u16 = 141;
const MENU_TOOLS: u16 = 142;
const MENU_LANGUAGE: u16 = 143;
const INDONESIAN: u16 = 144;
const ENGLISH: u16 = 145;
const PAGE_PICKER: u16 = 146;
const WHATS_NEW: u16 = 147;
const CHECK_UPDATE: u16 = 148;
const FIRST_RECENT_PDF: u16 = 200;
const FILE_RECENT_POSITION: i32 = 1;
const MENU_ROW: i32 = 28;
const PAGE_MARGIN: f32 = 16.0;
const PAGE_GAP: f32 = 12.0;
const MENU_BUTTONS: &[(u16, Label)] = &[
    (MENU_FILE, ("File", "File")),
    (MENU_VIEW, ("Tampilan", "View")),
    (MENU_TOOLS, ("Alat", "Tools")),
    (MENU_LANGUAGE, ("Bahasa", "Language")),
];
const FIT_LABEL: Label = ("Pas jendela", "Fit window");
const FIT_WIDTH_LABEL: Label = ("Pas lebar", "Fit width");
const OPEN_LABEL: Label = ("Buka PDF…", "Open PDF…");

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    Window,
    Width,
    Percent(u16),
}

#[derive(Clone, Copy, Default)]
struct PaintColors {
    status: HBRUSH,
    editor: HBRUSH,
    background: COLORREF,
    editor_background: COLORREF,
    foreground: COLORREF,
}

impl PaintColors {
    fn delete(self) {
        unsafe {
            let _ = DeleteObject(self.status);
            let _ = DeleteObject(self.editor);
        }
    }
}
const WM_SYNC_ZOOM_LABEL: u32 = WM_APP + 1;
const ZOOM_LEVELS: &[u16] = &[
    25, 40, 50, 60, 75, 80, 90, 100, 110, 120, 125, 140, 150, 175, 200, 250, 300, 400, 500,
];

struct Drag {
    ids: Vec<usize>,
    start: Point,
    bounds: (Point, Point),
    delta: Point,
    edge: Option<HighlightEdge>,
}

struct FormEdit {
    window: HWND,
    index: usize,
    bounds: (Point, Point),
    original: String,
    multiline: bool,
}

#[derive(Clone, Copy)]
enum HighlightEdge {
    Top,
    Bottom,
}

impl Drag {
    fn update(&mut self, point: Point) {
        let (a, b) = self.bounds;
        let dy = point.1 - self.start.1;
        let room = (b.1 - a.1 - 0.001).max(0.0);
        self.delta = match self.edge {
            Some(HighlightEdge::Top) => (0.0, dy.clamp(-a.1, room)),
            Some(HighlightEdge::Bottom) => (0.0, dy.clamp(-room, 1.0 - b.1)),
            None => (
                (point.0 - self.start.0).clamp(-a.0, 1.0 - b.0),
                dy.clamp(-a.1, 1.0 - b.1),
            ),
        };
    }

    fn translated(&self) -> (Point, Point) {
        (
            match self.edge {
                Some(HighlightEdge::Bottom) => self.bounds.0,
                _ => pdf::translate(self.bounds.0, self.delta),
            },
            match self.edge {
                Some(HighlightEdge::Top) => self.bounds.1,
                _ => pdf::translate(self.bounds.1, self.delta),
            },
        )
    }
}

const FILE_COMMANDS: &[(u16, Label)] = &[
    (OPEN, ("&Buka PDF…\tCtrl+O", "&Open PDF…\tCtrl+O")),
    (
        SAVE,
        (
            "&Simpan salinan…\tCtrl+Shift+S",
            "&Save a copy…\tCtrl+Shift+S",
        ),
    ),
    (CHECK_UPDATE, ("&Cek update…", "&Check for updates…")),
    (WHATS_NEW, ("&Riwayat update…", "&Update history…")),
    (EXIT, ("&Keluar", "E&xit")),
];
const VIEW_COMMANDS: &[(u16, Label)] = &[
    (
        PREVIOUS,
        ("&Halaman sebelumnya\tPage Up", "&Previous page\tPage Up"),
    ),
    (
        NEXT,
        ("Halaman &berikutnya\tPage Down", "&Next page\tPage Down"),
    ),
    (ZOOM_IN, ("&Perbesar\tCtrl++", "Zoom &in\tCtrl++")),
    (ZOOM_OUT, ("Per&kecil\tCtrl+-", "Zoom &out\tCtrl+-")),
    (FIT, ("&Pas ke jendela\tCtrl+0", "&Fit window\tCtrl+0")),
    (FIT_WIDTH, ("Pas ke &lebar\tCtrl+2", "Fit &width\tCtrl+2")),
    (THEME, ("Tema &gelap", "&Dark theme")),
];
const TOOLS: &[(u16, Label)] = &[
    (READ, ("&Pilih / geser\tEsc", "&Select / move\tEsc")),
    (TEXT, ("&Tambah teks…", "Add &text…")),
    (HIGHLIGHT, ("So&rot", "&Highlight")),
    (SKETCH, ("&Sketsa", "S&ketch")),
    (SIGN, ("&Gambar tanda tangan", "&Draw signature")),
    (PNG, ("I&mpor tanda tangan PNG…", "&Import PNG signature…")),
    (ERASE, ("&Hapus objek", "&Erase object")),
    (SHAPE, ("&Bentuk…", "S&hape…")),
    (
        UNDO,
        (
            "&Batalkan perubahan terakhir\tCtrl+Z",
            "&Undo last edit\tCtrl+Z",
        ),
    ),
];
const LANGUAGES: &[(u16, Label)] = &[
    (INDONESIAN, ("Bahasa &Indonesia", "Bahasa &Indonesia")),
    (ENGLISH, ("&English", "&English")),
];

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static PAINT_COLORS: Cell<PaintColors> = Cell::new(PaintColors::default());
}

struct PageLayout {
    top: f64,
    size: Point,
}

impl PageLayout {
    fn bottom(&self) -> f64 {
        self.top + f64::from(self.size.1)
    }
}

struct App {
    engine: &'static Pdfium,
    doc: Option<Document>,
    recent: RecentPdfs,
    canvas: Option<Canvas>,
    status: HWND,
    open_button: HWND,
    toolbar: Vec<(u16, HWND)>,
    menu: HMENU,
    menu_buttons: Vec<(u16, HWND)>,
    font: HFONT,
    action_font: HFONT,
    icon_font: HFONT,
    dark: bool,
    language: Language,
    toolbar_dividers: Vec<(i32, i32)>,
    dpi: f32,
    contrast: bool,
    editor: HWND,
    width: u32,
    height: u32,
    footer: i32,
    header: i32,
    resizing: bool,
    zoom: Zoom,
    zoom_picker: HWND,
    page_picker: HWND,
    scrollbar: HWND,
    scrollbar_skin: HWND,
    scrollbar_width: i32,
    drag: Option<Drag>,
    selection: Option<(Vec<usize>, (Point, Point))>,
    selected_highlight: Option<(usize, (Point, Point))>,
    highlight_band: (f32, f32),
    text_at: Option<Point>,
    form_edit: Option<FormEdit>,
    signature_group: u64,
    pan_x: f32,
    scroll_y: f64,
    page_sizes: Vec<Point>,
    pages: Vec<PageLayout>,
    size: Point,
    page_rect: D2D_RECT_F,
    tool: u16,
    colors: [usize; 4],
    shape: usize,
    gesture: Vec<Point>,
    area_dragged: bool,
    signature: Option<DynamicImage>,
    notice: Option<String>,
}

impl App {
    fn new(engine: &'static Pdfium, language: Language) -> Self {
        Self {
            engine,
            doc: None,
            recent: RecentPdfs::default(),
            canvas: None,
            status: HWND::default(),
            open_button: HWND::default(),
            toolbar: Vec::new(),
            menu: HMENU::default(),
            menu_buttons: Vec::new(),
            font: HFONT::default(),
            action_font: HFONT::default(),
            icon_font: HFONT::default(),
            dark: chrome::load_dark(),
            language,
            toolbar_dividers: Vec::new(),
            dpi: 1.0,
            contrast: chrome::high_contrast(),
            editor: HWND::default(),
            width: 0,
            height: 0,
            footer: 28,
            header: chrome::HEADER,
            resizing: false,
            zoom: Zoom::Window,
            zoom_picker: HWND::default(),
            page_picker: HWND::default(),
            scrollbar: HWND::default(),
            scrollbar_skin: HWND::default(),
            scrollbar_width: 0,
            drag: None,
            selection: None,
            selected_highlight: None,
            highlight_band: (0.0, 0.0),
            text_at: None,
            form_edit: None,
            signature_group: 0,
            pan_x: 0.0,
            scroll_y: 0.0,
            page_sizes: Vec::new(),
            pages: Vec::new(),
            size: (0.0, 0.0),
            page_rect: D2D_RECT_F::default(),
            tool: READ,
            colors: [0, 0, 1, 0],
            shape: 0,
            gesture: Vec::new(),
            area_dragged: false,
            signature: None,
            notice: None,
        }
    }

    fn resize(&mut self, hwnd: HWND) -> Result<()> {
        let mut rect = RECT::default();
        unsafe { GetClientRect(hwnd, &mut rect)? };
        self.width = rect.right.max(0) as u32;
        self.height = rect.bottom.max(0) as u32;
        let dpi = self.dpi;
        let px = |n: i32| (n as f32 * dpi).round() as i32;
        self.footer = px(chrome::FOOTER);
        let (w, h) = (self.width as i32, self.height as i32);
        self.scrollbar_width =
            unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, (self.dpi * 96.0).round() as u32) }
                .clamp(0, w);
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(windows::core::Error::from_win32().into());
            }
            let previous_font = SelectObject(dc, self.font);
            let text_width = |label| {
                chrome::text_width(
                    dc,
                    &mut self.language.text(label).encode_utf16().collect::<Vec<_>>(),
                )
            };
            let menu_widths: Vec<_> = MENU_BUTTONS
                .iter()
                .map(|&(_, label)| text_width(label) + 2 * px(12))
                .collect();
            let tool_widths: Vec<_> = chrome::TOOLS
                .iter()
                .map(|&(_, label, _)| {
                    text_width(label) + px(chrome::ICON_SIZE) + px(chrome::ICON_GAP) + 2 * px(10)
                })
                .collect();
            SelectObject(dc, previous_font);
            let _ = DeleteDC(dc);

            MoveWindow(
                self.status,
                px(if self.doc.is_some() { 152 } else { 22 }),
                (h - self.footer).max(0),
                (w - px(if self.doc.is_some() { 310 } else { 186 })).max(0),
                self.footer,
                true,
            )?;
            if !self.page_picker.is_invalid() {
                page_picker::layout(self.page_picker, h, self.footer, dpi)?;
            }
            MoveWindow(
                self.zoom_picker,
                (w - px(145)).max(0),
                (h - self.footer + px(4)).max(0),
                px(129),
                px(chrome::FOOTER - 8),
                true,
            )?;
            let mut menu_left = px(12);
            for ((_, button), width) in self.menu_buttons.iter().zip(menu_widths) {
                MoveWindow(*button, menu_left, px(2), width, px(MENU_ROW - 4), true)?;
                menu_left += width + px(2);
            }
            let mut left = px(16);
            let mut row = 0;
            self.toolbar_dividers.clear();
            let theme_width = *tool_widths.last().unwrap();
            for (index, (&(id, button), &width)) in
                self.toolbar.iter().zip(&tool_widths).enumerate()
            {
                if id == THEME {
                    MoveWindow(
                        button,
                        (w - width - px(16)).max(0),
                        px(MENU_ROW + 10),
                        width,
                        px(36),
                        true,
                    )?;
                    continue;
                }
                let mut limit = if row == 0 {
                    w - theme_width - px(28)
                } else {
                    w - px(16)
                };
                if left + width > limit && left > px(16) {
                    left = px(16);
                    row += 1;
                    limit = w - px(16);
                }
                let top = px(MENU_ROW + 10 + row * 42);
                MoveWindow(button, left, top, width, px(36), true)?;
                if matches!(id, SAVE | PNG)
                    && left + width + px(19) + tool_widths[index + 1] <= limit
                {
                    self.toolbar_dividers.push((left + width + px(9), top));
                    left += width + px(19);
                } else {
                    left += width + px(3);
                }
            }
            self.header = px(MENU_ROW + chrome::HEADER + row * 42);
            for bar in [self.scrollbar_skin, self.scrollbar]
                .into_iter()
                .filter(|bar| !bar.is_invalid())
            {
                MoveWindow(
                    bar,
                    w - self.scrollbar_width,
                    self.header,
                    self.scrollbar_width,
                    (h - self.footer - self.header).max(0),
                    true,
                )?;
            }
            let hero_top = (self.header + h - self.footer - px(chrome::HERO_H)) / 2;
            MoveWindow(
                self.open_button,
                (w - px(150)) / 2,
                hero_top + px(180),
                px(150),
                px(42),
                true,
            )?;
        }
        if w > 0 && h > self.footer {
            if let Some(canvas) = &self.canvas
                && canvas.resize(self.width, self.height).is_err()
            {
                self.canvas = None;
            }
            self.layout();
            self.update_view(hwnd)?;
        }
        Ok(())
    }

    fn viewport(&self) -> D2D_RECT_F {
        let top = self.header as f32;
        D2D_RECT_F {
            left: 0.0,
            top,
            right: self.width as f32
                - if self.doc.is_some() {
                    self.scrollbar_width as f32
                } else {
                    0.0
                },
            bottom: (self.height.saturating_sub(self.footer as u32) as f32).max(top),
        }
    }

    fn fit_scale(&self, (w, h): Point) -> f32 {
        let area = self.viewport();
        ((area.right - area.left - 2.0 * PAGE_MARGIN).max(1.0) / w)
            .min((area.bottom - area.top - 2.0 * PAGE_MARGIN).max(1.0) / h)
    }

    fn page_scale(&self, (w, h): Point) -> f32 {
        match self.zoom {
            Zoom::Window => self.fit_scale((w, h)),
            Zoom::Width => {
                let area = self.viewport();
                (area.right - area.left - 2.0 * PAGE_MARGIN).max(1.0) / w
            }
            Zoom::Percent(percent) => f32::from(percent) * self.actual_scale() / 100.0,
        }
    }

    fn actual_scale(&self) -> f32 {
        self.dpi * 96.0 / 72.0
    }

    fn zoom_to(&mut self, hwnd: HWND, zoom: Zoom) -> Result<()> {
        self.zoom = zoom;
        self.drag = None;
        self.selection = None;
        self.gesture.clear();
        if !matches!(zoom, Zoom::Percent(_)) {
            self.pan_x = 0.0;
        }
        self.layout();
        self.update_view(hwnd)
    }

    fn show_menu(&mut self, hwnd: HWND, id: u16) -> Result<()> {
        let index = usize::from(id - MENU_FILE);
        let picked = unsafe {
            let mut anchor = RECT::default();
            GetWindowRect(self.menu_buttons[index].1, &mut anchor)?;
            let popup = GetSubMenu(self.menu, index as i32);
            if id == MENU_FILE {
                populate_recent_menu(
                    GetSubMenu(popup, FILE_RECENT_POSITION),
                    self.recent.paths(),
                    self.language,
                )?;
            }
            TrackPopupMenuEx(
                popup,
                (TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN).0,
                anchor.left,
                anchor.bottom,
                hwnd,
                None,
            )
            .0
        };
        if picked != 0 {
            self.command(hwnd, picked as u16)?;
        }
        Ok(())
    }

    fn show_zoom_menu(&mut self, hwnd: HWND) -> Result<()> {
        if self.doc.is_none() {
            return Ok(());
        }
        let picked = unsafe {
            let mut anchor = RECT::default();
            GetWindowRect(self.zoom_picker, &mut anchor)?;
            let menu = CreatePopupMenu()?;
            let result = (|| -> windows::core::Result<i32> {
                let flag = |selected| MF_STRING | if selected { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(
                    menu,
                    flag(self.zoom == Zoom::Window),
                    1,
                    PCWSTR(wide(self.language.text(FIT_LABEL)).as_ptr()),
                )?;
                AppendMenuW(
                    menu,
                    flag(self.zoom == Zoom::Width),
                    2,
                    PCWSTR(wide(self.language.text(FIT_WIDTH_LABEL)).as_ptr()),
                )?;
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                for (i, level) in ZOOM_LEVELS.iter().enumerate() {
                    let label = wide(&format!("{level}%"));
                    AppendMenuW(
                        menu,
                        flag(self.zoom == Zoom::Percent(*level)),
                        i + 3,
                        PCWSTR(label.as_ptr()),
                    )?;
                }
                Ok(TrackPopupMenuEx(
                    menu,
                    (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN | TPM_BOTTOMALIGN).0,
                    anchor.right,
                    anchor.top,
                    hwnd,
                    None,
                )
                .0)
            })();
            let _ = DestroyMenu(menu);
            result?
        };
        match picked {
            0 => Ok(()),
            1 => self.zoom_to(hwnd, Zoom::Window),
            2 => self.zoom_to(hwnd, Zoom::Width),
            n => ZOOM_LEVELS
                .get((n - 3) as usize)
                .map_or(Ok(()), |&level| self.zoom_to(hwnd, Zoom::Percent(level))),
        }
    }

    fn update_fonts(&mut self, hwnd: HWND) {
        self.dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32 / 96.0;
        let font = chrome::font((14.0 * self.dpi).round() as i32, 400);
        let action = chrome::font((15.0 * self.dpi).round() as i32, 600);
        let icons = chrome::icon_font((chrome::ICON_SIZE as f32 * self.dpi).round() as i32);
        unsafe {
            for control in [self.status, self.editor, self.zoom_picker, self.page_picker]
                .into_iter()
                .chain(
                    self.toolbar
                        .iter()
                        .chain(&self.menu_buttons)
                        .map(|(_, button)| *button),
                )
            {
                SendMessageW(control, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            }
            SendMessageW(
                self.open_button,
                WM_SETFONT,
                WPARAM(action.0 as usize),
                LPARAM(1),
            );
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.action_font);
            let _ = DeleteObject(self.icon_font);
        }
        self.font = font;
        self.action_font = action;
        self.icon_font = icons;
    }

    fn position_editor(&self) {
        if let Some(edit) = &self.form_edit {
            let (a, b) = self.form_rect(edit.bounds);
            let area = self.viewport();
            let width = (b.x - a.x)
                .max((64.0 * self.dpi).round() as i32)
                .min((area.right - area.left) as i32);
            let height = (b.y - a.y).max((24.0 * self.dpi).round() as i32);
            let x = a.x.clamp(
                area.left as i32,
                (area.right as i32 - width).max(area.left as i32),
            );
            let y = a.y.clamp(
                area.top as i32,
                (area.bottom as i32 - height).max(area.top as i32),
            );
            unsafe {
                let _ = MoveWindow(edit.window, x, y, width, height, true);
            }
        }
        if let Some(at) = self.text_at {
            let r = self.page_rect;
            let area = self.viewport();
            let editor_width = (260.0 * self.dpi).round().min(area.right - area.left);
            let editor_height = (29.0 * self.dpi).round();
            let x = (r.left + at.0 * (r.right - r.left) - 3.0)
                .clamp(area.left, area.right - editor_width);
            let y = (r.top + at.1 * (r.bottom - r.top) - 4.0)
                .clamp(area.top, area.top.max(area.bottom - editor_height));
            unsafe {
                let _ = MoveWindow(
                    self.editor,
                    x.round() as i32,
                    y.round() as i32,
                    editor_width as i32,
                    editor_height as i32,
                    true,
                );
            }
        }
    }

    fn form_rect(&self, (a, b): (Point, Point)) -> (POINT, POINT) {
        let rect = self.page_rect;
        let to_client = |(x, y): Point| POINT {
            x: (rect.left + x * (rect.right - rect.left)).round() as i32,
            y: (rect.top + y * (rect.bottom - rect.top)).round() as i32,
        };
        (to_client(a), to_client(b))
    }

    fn layout(&mut self) {
        let Some(doc) = &self.doc else {
            return;
        };
        let index = doc.index as usize;
        let anchor = self.pages.get(index).map_or(0.0, |page| {
            (self.scroll_y + f64::from(PAGE_MARGIN) - page.top) / f64::from(page.size.1)
        });
        let mut top = f64::from(PAGE_MARGIN);
        self.pages = self
            .page_sizes
            .iter()
            .map(|&(w, h)| {
                let scale = self.page_scale((w, h));
                let page = PageLayout {
                    top,
                    size: ((w * scale).round().max(1.0), (h * scale).round().max(1.0)),
                };
                top = page.bottom() + f64::from((PAGE_GAP * self.dpi).round());
                page
            })
            .collect();
        let page = &self.pages[index];
        self.scroll_y = (page.top - f64::from(PAGE_MARGIN) + anchor * f64::from(page.size.1))
            .clamp(0.0, self.max_scroll());
    }

    fn max_scroll(&self) -> f64 {
        let area = self.viewport();
        self.pages.last().map_or(0.0, |page| {
            (page.bottom() + f64::from(PAGE_MARGIN) - f64::from(area.bottom - area.top)).max(0.0)
        })
    }

    fn scrollbar_info(&self) -> SCROLLINFO {
        let area = self.viewport();
        let height = f64::from(area.bottom - area.top);
        let limit = self.max_scroll();
        // Keep the native range representable while retaining pixel precision in ordinary PDFs.
        let scale = (1_000_000.0 / (height + limit)).min(1.0);
        let page = (height * scale).round().max(1.0) as u32;
        let steps = (limit * scale).round().max(1.0) as i32;
        SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
            nMin: 0,
            nMax: steps + page as i32 - 1,
            nPage: page,
            nPos: if limit > 0.0 {
                (self.scroll_y / limit * f64::from(steps)).round() as i32
            } else {
                0
            },
            nTrackPos: 0,
        }
    }

    fn sync_scrollbar(&self) {
        if self.scrollbar.is_invalid() {
            return;
        }
        let area = self.viewport();
        let visible = self.max_scroll() > 0.0 && area.bottom > area.top;
        unsafe {
            if visible {
                SetScrollInfo(
                    self.scrollbar,
                    SB_CTL,
                    &self.scrollbar_info(),
                    self.contrast,
                );
            }
            let _ = ShowWindow(
                self.scrollbar_skin,
                if visible && !self.contrast {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
            let _ = ShowWindow(self.scrollbar, if visible { SW_SHOWNA } else { SW_HIDE });
            if visible && !self.contrast {
                repaint(self.scrollbar_skin);
            }
        }
    }

    fn scroll_from_bar(&mut self, hwnd: HWND, command: SCROLLBAR_COMMAND) -> Result<()> {
        let area = self.viewport();
        let line = 50.0 * f64::from(self.dpi);
        let page = (f64::from(area.bottom - area.top) - line).max(line);
        let limit = self.max_scroll();
        let delta = match command {
            SB_LINEUP => -line,
            SB_LINEDOWN => line,
            SB_PAGEUP => -page,
            SB_PAGEDOWN => page,
            SB_TOP => -self.scroll_y,
            SB_BOTTOM => limit - self.scroll_y,
            SB_THUMBTRACK => {
                let mut info = self.scrollbar_info();
                let steps = f64::from(info.nMax - info.nPage as i32 + 1);
                info.fMask = SIF_TRACKPOS;
                unsafe { GetScrollInfo(self.scrollbar, SB_CTL, &mut info)? };
                limit * f64::from(info.nTrackPos) / steps - self.scroll_y
            }
            _ => return Ok(()),
        };
        self.scroll_by(hwnd, 0.0, delta)
    }

    fn stack_top(&self) -> f64 {
        let area = self.viewport();
        let height = f64::from(area.bottom - area.top);
        let content = self.pages.last().map_or(0.0, PageLayout::bottom) + f64::from(PAGE_MARGIN);
        f64::from(area.top) + ((height - content) / 2.0).max(0.0) - self.scroll_y
    }

    fn visible_pages(&self) -> Range<usize> {
        let area = self.viewport();
        let top = self.stack_top();
        let first = self
            .pages
            .partition_point(|page| page.bottom() <= f64::from(area.top) - top);
        let end = self
            .pages
            .partition_point(|page| page.top < f64::from(area.bottom) - top);
        first.min(end)..end
    }

    fn page_bounds(&self, index: usize) -> D2D_RECT_F {
        let area = self.viewport();
        let page = &self.pages[index];
        let (w, h) = page.size;
        let left = ((area.left + area.right - w) / 2.0 + self.pan_x).round();
        let top = (self.stack_top() + page.top).round() as f32;
        D2D_RECT_F {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }

    fn update_active_page(&mut self) {
        if let Some(doc) = &self.doc
            && let Some(&size) = self.page_sizes.get(doc.index as usize)
            && (doc.index as usize) < self.pages.len()
        {
            self.size = size;
            self.page_rect = self.page_bounds(doc.index as usize);
        }
        self.position_editor();
    }

    fn refresh(&mut self, hwnd: HWND) -> Result<()> {
        if let Some(canvas) = &mut self.canvas {
            canvas.retain_pages(0..0);
        }
        self.update_view(hwnd)
    }

    fn update_view(&mut self, hwnd: HWND) -> Result<()> {
        self.sync_scrollbar();
        if self.width == 0 || self.height <= self.footer as u32 {
            return Ok(());
        }
        let visible = self.visible_pages();
        let area = self.viewport();
        let max_width = self.pages[visible.clone()]
            .iter()
            .map(|page| page.size.0)
            .fold(0.0, f32::max);
        let overflow = ((max_width - (area.right - area.left)) / 2.0 + PAGE_MARGIN).max(0.0);
        self.pan_x = self.pan_x.clamp(-overflow, overflow);
        self.update_active_page();
        if self.canvas.is_none() {
            self.canvas = Some(Canvas::new(hwnd, self.width, self.height, self.dpi)?);
        }
        self.canvas.as_mut().unwrap().retain_pages(visible.clone());
        repaint(hwnd);
        if let Some(doc) = &self.doc {
            for index in visible {
                let rect = self.page_bounds(index);
                let (w, h) = self.pages[index].size;
                let scale = (pdf::MAX_EDGE / w.max(h))
                    .min((pdf::MAX_PIXELS / (w * h)).sqrt())
                    .min(1.0);
                let width = (w * scale).round().max(1.0) as i32;
                let height = (h * scale).round().max(1.0) as i32;
                self.canvas.as_mut().unwrap().set_page(
                    index,
                    rect,
                    (width, height),
                    self.resizing,
                    || doc.render_page(index as u16, width, height),
                )?;
            }
        }
        Ok(())
    }

    fn scroll_by(&mut self, hwnd: HWND, x: f32, y: f64) -> Result<()> {
        if self.pages.is_empty() || self.drag.is_some() || !self.gesture.is_empty() {
            return Ok(());
        }
        let limit = self.max_scroll();
        let next = (self.scroll_y + y).clamp(0.0, limit);
        if next == self.scroll_y && x == 0.0 {
            return Ok(());
        }
        let page_changed = if next != self.scroll_y {
            self.finish_form(hwnd, true)?;
            self.scroll_y = next;
            let area = self.viewport();
            let index = if next == 0.0 {
                0
            } else if next == limit {
                self.pages.len() - 1
            } else {
                self.visible_pages()
                    .max_by_key(|&index| {
                        let rect = self.page_bounds(index);
                        (rect.bottom.min(area.bottom) - rect.top.max(area.top)) as i32
                    })
                    .unwrap_or(self.doc.as_ref().unwrap().index as usize)
            };
            self.select_page(index as u16)
        } else {
            false
        };
        self.pan_x += x;
        self.update_view(hwnd)?;
        if page_changed {
            self.sync(hwnd);
        }
        Ok(())
    }

    fn apply_theme(&self, hwnd: HWND) {
        unsafe {
            let dark = self.dark && !self.contrast;
            let (background, editor_background, foreground) = if self.contrast {
                let background = COLORREF(GetSysColor(COLOR_BTNFACE));
                (
                    background,
                    COLORREF(GetSysColor(COLOR_WINDOW)),
                    COLORREF(GetSysColor(COLOR_BTNTEXT)),
                )
            } else if dark {
                (
                    chrome::colorref(chrome::DARK_SURFACE),
                    chrome::colorref(0x141b27),
                    chrome::colorref(chrome::DARK_TEXT),
                )
            } else {
                (
                    chrome::colorref(chrome::LIGHT_SURFACE),
                    COLORREF(GetSysColor(COLOR_WINDOW)),
                    chrome::colorref(chrome::LIGHT_TEXT),
                )
            };
            PAINT_COLORS.with(|colors| {
                colors
                    .replace(PaintColors {
                        status: CreateSolidBrush(background),
                        editor: CreateSolidBrush(editor_background),
                        background,
                        editor_background,
                        foreground,
                    })
                    .delete()
            });
            let default = COLORREF(u32::MAX);
            let caption = if dark {
                chrome::colorref(chrome::DARK_SURFACE)
            } else {
                default
            };
            let text = if dark {
                chrome::colorref(chrome::DARK_TEXT)
            } else {
                default
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                (&caption as *const COLORREF).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                (&text as *const COLORREF).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            );
            let _ = InvalidateRect(self.status, None, true);
            let _ = InvalidateRect(self.editor, None, true);
        }
        for &(_, button) in &self.menu_buttons {
            repaint(button);
        }
        repaint(self.open_button);
        repaint(self.zoom_picker);
        scrollbar::theme(self.scrollbar_skin, self.dark);
        self.sync_scrollbar();
        repaint(hwnd);
    }

    fn set_language(&mut self, language: Language) -> Result<()> {
        let menu = make_menu(language)?;
        let old = std::mem::replace(&mut self.menu, menu);
        self.language = language;
        unsafe {
            if !old.is_invalid() {
                let _ = DestroyMenu(old);
            }
            for ((_, button), (_, label)) in self.menu_buttons.iter().zip(MENU_BUTTONS) {
                let _ = SetWindowTextW(*button, PCWSTR(wide(language.text(*label)).as_ptr()));
                repaint(*button);
            }
            for ((_, button), (_, label, _)) in self.toolbar.iter().zip(chrome::TOOLS) {
                let _ = SetWindowTextW(*button, PCWSTR(wide(language.text(*label)).as_ptr()));
                repaint(*button);
            }
            let _ = SetWindowTextW(
                self.open_button,
                PCWSTR(wide(language.text(OPEN_LABEL)).as_ptr()),
            );
            let cue = wide(language.text(("Teks untuk ditambahkan", "Text to add")));
            SendMessageW(
                self.editor,
                EM_SETCUEBANNER,
                WPARAM(1),
                LPARAM(cue.as_ptr() as isize),
            );
        }
        Ok(())
    }

    fn sync(&self, hwnd: HWND) {
        let language = self.language;
        let (title, dirty) = match &self.doc {
            Some(doc) => {
                let name = doc.source.file_name().unwrap_or_default().to_string_lossy();
                let dirty = doc.dirty();
                (
                    format!("{}{name} | HubbyPDF", if dirty { "* " } else { "" }),
                    dirty,
                )
            }
            None => ("HubbyPDF".into(), false),
        };
        let hint = language.text(match self.tool {
            READ if self.form_edit.is_some() => (
                "Enter untuk menyimpan nilai kolom · Esc untuk batal.",
                "Enter to apply the field value · Esc to cancel.",
            ),
            READ if self.doc.as_ref().is_some_and(Document::has_form) && !dirty => (
                "Klik kolom formulir untuk mengisi.",
                "Click a form field to fill it in.",
            ),
            TEXT if self.text_at.is_some() => (
                "Ketik teks · Enter untuk menempatkan, Esc untuk batal.",
                "Type text · Enter to place, Esc to cancel.",
            ),
            TEXT => (
                "Klik posisi teks pada halaman.",
                "Click where you want to add text.",
            ),
            READ if self.doc.is_some() && !dirty => {
                ("Seret objek untuk menggeser.", "Drag an object to move it.")
            }
            HIGHLIGHT => (
                "Sorot · Seret mendatar, lalu tarik pegangan untuk mengubah tinggi.",
                "Highlight · Drag horizontally, then pull a handle to adjust the height.",
            ),
            SKETCH => ("Sketsa · Gambar di halaman.", "Sketch · Draw on the page."),
            SIGN => (
                "Tanda tangan · Gambar di halaman.",
                "Signature · Draw on the page.",
            ),
            PNG => (
                "Tanda tangan PNG · Seret untuk menentukan ukuran, atau tekan Enter.",
                "PNG signature · Drag to size it, or press Enter.",
            ),
            ERASE => (
                "Klik objek tambahan untuk menghapusnya.",
                "Click an object you added to erase it.",
            ),
            SHAPE => ("Seret untuk menggambar.", "Drag to draw."),
            _ if dirty => ("Perubahan belum disimpan", "Unsaved changes"),
            _ => ("", ""),
        });
        let right = self.notice.as_deref().unwrap_or(hint);
        let status = if self.tool == SHAPE && self.notice.is_none() {
            format!("{} · {right}", language.text(SHAPES[self.shape].0))
        } else {
            right.to_owned()
        };
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(wide(&title).as_ptr()));
            let _ = SetWindowTextW(self.status, PCWSTR(wide(&status).as_ptr()));
            let _ = ShowWindow(
                self.open_button,
                if self.doc.is_some() { SW_HIDE } else { SW_SHOW },
            );
            let _ = ShowWindow(
                self.editor,
                if self.text_at.is_some() {
                    SW_SHOW
                } else {
                    SW_HIDE
                },
            );
            let _ = EnableWindow(self.zoom_picker, self.doc.is_some());
            page_picker::sync(self.page_picker, self.doc.as_ref());
            // Owner-drawn buttons can request a synchronous repaint during WM_SETTEXT.
            let _ = PostMessageW(hwnd, WM_SYNC_ZOOM_LABEL, WPARAM(0), LPARAM(0));
            for &(id, button) in &self.toolbar {
                let enabled = matches!(id, OPEN | THEME)
                    || self.doc.as_ref().is_some_and(|doc| match id {
                        UNDO => doc.can_undo(),
                        _ => true,
                    });
                let _ = EnableWindow(button, enabled);
                repaint(button);
            }
            let menu = self.menu;
            for &(id, _) in VIEW_COMMANDS
                .iter()
                .chain(TOOLS)
                .chain(&FILE_COMMANDS[1..2])
            {
                let enabled = id == THEME
                    || self.doc.as_ref().is_some_and(|doc| match id {
                        PREVIOUS => doc.index > 0,
                        NEXT => doc.index + 1 < doc.count(),
                        UNDO => doc.can_undo(),
                        _ => true,
                    });
                let _ = EnableMenuItem(
                    menu,
                    id as u32,
                    MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
                );
            }
            let _ = CheckMenuItem(
                menu,
                THEME as u32,
                (MF_BYCOMMAND | if self.dark { MF_CHECKED } else { MF_UNCHECKED }).0,
            );
            for &(id, _) in TOOLS.iter().filter(|(id, _)| *id != UNDO) {
                let _ = CheckMenuItem(
                    menu,
                    id as u32,
                    (MF_BYCOMMAND
                        | if id == self.tool && self.doc.is_some() {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        })
                    .0,
                );
            }
            let _ = CheckMenuRadioItem(
                menu,
                INDONESIAN as u32,
                ENGLISH as u32,
                if language == Language::English {
                    ENGLISH
                } else {
                    INDONESIAN
                } as u32,
                MF_BYCOMMAND.0,
            );
        }
    }

    fn open(&mut self, hwnd: HWND, path: PathBuf) -> Result<()> {
        let doc = Document::open(self.engine, path)?;
        let sizes = doc.sizes()?;
        page_picker::populate(self.page_picker, doc.count())?;
        self.doc = Some(doc);
        self.page_sizes = sizes;
        self.pages.clear();
        if let Some(canvas) = &mut self.canvas {
            canvas.retain_pages(0..0);
        }
        unsafe {
            let _ = SetFocus(hwnd);
        }
        self.tool = READ;
        self.signature = None;
        self.gesture.clear();
        self.zoom = Zoom::Window;
        self.drag = None;
        self.selection = None;
        self.selected_highlight = None;
        self.text_at = None;
        self.pan_x = 0.0;
        self.scroll_y = 0.0;
        self.resize(hwnd)?;
        if self
            .recent
            .remember(&self.doc.as_ref().unwrap().source)
            .is_err()
        {
            self.notice = Some(
                self.language
                    .text(("Riwayat PDF gagal disimpan.", "Could not save recent PDFs."))
                    .into(),
            );
        }
        Ok(())
    }

    fn go_to_page(&mut self, hwnd: HWND, index: u16) -> Result<()> {
        self.finish_form(hwnd, true)?;
        let Some(doc) = &self.doc else {
            return Ok(());
        };
        if index == doc.index || index >= doc.count() {
            return Ok(());
        }
        self.select_page(index);
        self.jump_to_page(index, 0.0);
        self.update_view(hwnd)
    }

    fn jump_to_page(&mut self, index: u16, top: f32) {
        if let Some(page) = self.pages.get(index as usize) {
            let y = page.top + f64::from(top) * f64::from(page.size.1);
            self.scroll_y = (y - f64::from(PAGE_MARGIN)).min(self.max_scroll());
            self.pan_x = 0.0;
        }
    }

    fn select_page(&mut self, index: u16) -> bool {
        let doc = self.doc.as_mut().unwrap();
        if doc.index == index {
            return false;
        }
        doc.index = index;
        self.notice = None;
        self.gesture.clear();
        self.drag = None;
        self.selection = None;
        self.selected_highlight = None;
        self.text_at = None;
        unsafe {
            let _ = SetWindowTextW(self.editor, w!(""));
        }
        true
    }

    fn color_slot(&self) -> Option<usize> {
        match self.tool {
            TEXT => Some(0),
            SKETCH => Some(1),
            SIGN => Some(2),
            SHAPE => Some(3),
            _ => None,
        }
    }

    fn ink_color(&self) -> PdfColor {
        self.color_slot()
            .map_or(PdfColor::BLACK, |slot| COLORS[self.colors[slot]].1)
    }

    fn tool_options(
        &self,
        hwnd: HWND,
        id: u16,
        labels: impl Iterator<Item = Label>,
        selected: usize,
    ) -> Result<Option<usize>> {
        let Some((_, button)) = self.toolbar.iter().find(|(tool, _)| *tool == id) else {
            return Ok(None);
        };
        unsafe {
            let mut anchor = RECT::default();
            GetWindowRect(*button, &mut anchor)?;
            let menu = CreatePopupMenu()?;
            let mut swatches = Vec::new();
            let result = (|| -> Result<i32> {
                for (index, label) in labels.enumerate() {
                    let label = wide(self.language.text(label));
                    let check = if index == selected {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    };
                    AppendMenuW(menu, MF_STRING | check, index + 1, PCWSTR(label.as_ptr()))?;
                    if matches!(id, TEXT | SKETCH | SIGN) {
                        let swatch = chrome::ColorSwatch::new(COLORS[index].1, self.dpi);
                        let info = MENUITEMINFOW {
                            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                            fMask: MIIM_BITMAP,
                            hbmpItem: swatch.0,
                            ..Default::default()
                        };
                        SetMenuItemInfoW(menu, index as u32, true, &info)?;
                        swatches.push(swatch);
                    }
                }
                if id == SHAPE {
                    AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
                    let heading = wide(self.language.text(("Warna", "Color")));
                    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(heading.as_ptr()))?;
                    for (index, (label, color)) in COLORS.iter().enumerate() {
                        let label = wide(self.language.text(*label));
                        let check = if self.colors[3] == index {
                            MF_CHECKED
                        } else {
                            MF_UNCHECKED
                        };
                        let command = SHAPES.len() + index + 1;
                        AppendMenuW(menu, MF_STRING | check, command, PCWSTR(label.as_ptr()))?;
                        let swatch = chrome::ColorSwatch::new(*color, self.dpi);
                        let info = MENUITEMINFOW {
                            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                            fMask: MIIM_BITMAP,
                            hbmpItem: swatch.0,
                            ..Default::default()
                        };
                        SetMenuItemInfoW(menu, command as u32, false, &info)?;
                        swatches.push(swatch);
                    }
                }
                Ok(TrackPopupMenuEx(
                    menu,
                    (TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN).0,
                    anchor.left,
                    anchor.bottom,
                    hwnd,
                    None,
                )
                .0)
            })();
            let _ = DestroyMenu(menu);
            Ok(usize::try_from(result? - 1).ok())
        }
    }

    fn discard_allowed(&self, hwnd: HWND) -> bool {
        !self.doc.as_ref().is_some_and(Document::dirty)
            || unsafe {
                MessageBoxW(
                    hwnd,
                    PCWSTR(
                        wide(self.language.text((
                            "Buang perubahan yang belum disimpan?",
                            "Discard unsaved changes?",
                        )))
                        .as_ptr(),
                    ),
                    w!("HubbyPDF"),
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                ) == IDYES
            }
    }

    fn command(&mut self, hwnd: HWND, id: u16) -> Result<()> {
        self.finish_form(hwnd, true)?;
        self.notice = None;
        if (MENU_FILE..=MENU_LANGUAGE).contains(&id) {
            return self.show_menu(hwnd, id);
        }
        if matches!(id, INDONESIAN | ENGLISH) {
            let language = if id == ENGLISH {
                Language::English
            } else {
                Language::Indonesian
            };
            if language != self.language {
                self.set_language(language)?;
                self.resize(hwnd)?;
                if language.save().is_err() {
                    self.notice = Some(
                        language
                            .text((
                                "Bahasa diubah. Preferensi gagal disimpan.",
                                "Language changed. Could not save the preference.",
                            ))
                            .into(),
                    );
                }
                repaint(hwnd);
            }
            return Ok(());
        }
        if id == CHECK_UPDATE {
            update::check(hwnd, true);
            return Ok(());
        }
        if id == WHATS_NEW {
            show_release_notes(hwnd, self.language, &changelog::history(), false);
            return Ok(());
        }
        if id == THEME {
            self.dark = !self.dark;
            self.apply_theme(hwnd);
            if chrome::save_theme(self.dark).is_err() {
                self.notice = Some(
                    self.language
                        .text((
                            "Tema diubah. Preferensi gagal disimpan.",
                            "Theme changed. Could not save the preference.",
                        ))
                        .into(),
                );
            }
            return Ok(());
        }
        if id == OPEN {
            if let Some(path) = choose_file(hwnd, FileKind::Pdf, None, self.language)?
                && self.discard_allowed(hwnd)
            {
                self.open(hwnd, path)?;
            }
            return Ok(());
        }
        if let Some(index) = id.checked_sub(FIRST_RECENT_PDF)
            && let Some(path) = self.recent.paths().get(usize::from(index)).cloned()
        {
            if self.discard_allowed(hwnd)
                && let Err(error) = self.open(hwnd, path)
            {
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                {
                    return Err(Message((
                        "PDF ini tidak ditemukan. Jika dipindahkan, buka dari lokasi barunya.",
                        "This PDF could not be found. If it was moved, open it from its new location.",
                    ))
                    .into());
                }
                return Err(error);
            }
            return Ok(());
        }
        if id == EXIT {
            if self.discard_allowed(hwnd) {
                unsafe { DestroyWindow(hwnd)? };
            }
            return Ok(());
        }
        if id == SHAPE && self.doc.is_some() {
            let Some(shape) =
                self.tool_options(hwnd, SHAPE, SHAPES.iter().map(|item| item.0), self.shape)?
            else {
                return Ok(());
            };
            if shape < SHAPES.len() {
                self.shape = shape;
            } else {
                self.colors[3] = shape - SHAPES.len();
            }
        }
        if let Some(doc) = &self.doc
            && matches!(id, PREVIOUS | NEXT)
        {
            let index = if id == PREVIOUS {
                doc.index.saturating_sub(1)
            } else {
                (doc.index + 1).min(doc.count() - 1)
            };
            return self.go_to_page(hwnd, index);
        }
        let Some(doc) = self.doc.as_mut() else {
            return Ok(());
        };
        self.gesture.clear();
        self.drag = None;
        self.selection = None;
        if matches!(
            id,
            UNDO | READ | TEXT | HIGHLIGHT | SKETCH | SIGN | ERASE | SHAPE
        ) {
            self.selected_highlight = None;
            self.text_at = None;
            unsafe {
                let _ = SetWindowTextW(self.editor, w!(""));
            }
        }
        match id {
            SAVE => {
                let name = format!(
                    "{} - {}.pdf",
                    doc.source.file_stem().unwrap_or_default().to_string_lossy(),
                    self.language.text(("salinan", "copy"))
                );
                if let Some(path) = choose_file(hwnd, FileKind::Save, Some(&name), self.language)? {
                    doc.save_copy(&path)?;
                    self.notice = Some(
                        self.language
                            .text(("Salinan PDF disimpan.", "PDF copy saved."))
                            .into(),
                    );
                }
            }
            ZOOM_OUT | ZOOM_IN | FIT | FIT_WIDTH => {
                let current = self.page_scale(self.size) / self.actual_scale() * 100.0;
                let zoom = match id {
                    ZOOM_IN => Zoom::Percent(
                        ZOOM_LEVELS
                            .iter()
                            .copied()
                            .find(|n| f32::from(*n) > current + 0.1)
                            .unwrap_or(500),
                    ),
                    ZOOM_OUT => Zoom::Percent(
                        ZOOM_LEVELS
                            .iter()
                            .rev()
                            .copied()
                            .find(|n| f32::from(*n) < current - 0.1)
                            .unwrap_or(25),
                    ),
                    FIT_WIDTH => Zoom::Width,
                    _ => Zoom::Window,
                };
                self.zoom_to(hwnd, zoom)?;
            }
            UNDO => {
                let previous = doc.index;
                doc.undo()?;
                if doc.index != previous {
                    let index = doc.index;
                    self.jump_to_page(index, 0.0);
                }
                self.refresh(hwnd)?;
            }
            PNG => {
                if let Some(path) = choose_file(hwnd, FileKind::Png, None, self.language)? {
                    let mut reader = ImageReader::with_format(
                        std::io::BufReader::new(std::fs::File::open(path)?),
                        image::ImageFormat::Png,
                    );
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(4096);
                    limits.max_image_height = Some(4096);
                    limits.max_alloc = Some(80 * 1024 * 1024);
                    reader.limits(limits);
                    let image = reader.decode()?;
                    self.signature = Some(if image.width().max(image.height()) > 1024 {
                        image.resize(1024, 1024, image::imageops::FilterType::Triangle)
                    } else {
                        image
                    });
                    self.text_at = None;
                    self.selected_highlight = None;
                    self.tool = PNG;
                    unsafe {
                        let _ = SetFocus(hwnd);
                    }
                }
            }
            READ | TEXT | HIGHLIGHT | SKETCH | SIGN | ERASE | SHAPE => {
                if id == SIGN && self.tool != SIGN {
                    self.signature_group += 1;
                }
                self.tool = id;
                self.signature = None;
                self.sync(hwnd);
                if matches!(id, TEXT | SKETCH | SIGN) {
                    let slot = self.color_slot().unwrap();
                    if let Some(color) = self.tool_options(
                        hwnd,
                        id,
                        COLORS.iter().map(|item| item.0),
                        self.colors[slot],
                    )? {
                        self.colors[slot] = color;
                    }
                }
                unsafe {
                    let _ = SetFocus(hwnd);
                }
            }
            _ => {}
        }
        self.update_active_page();
        repaint(hwnd);
        Ok(())
    }

    fn page_at(&self, (x, y): Point) -> Option<u16> {
        let area = self.viewport();
        if x < area.left || x >= area.right || y < area.top || y >= area.bottom {
            return None;
        }
        self.visible_pages()
            .find(|&index| {
                let rect = self.page_bounds(index);
                x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
            })
            .map(|index| index as u16)
    }

    fn over_pdf_link(&mut self, (x, y): Point) -> bool {
        if self.tool != READ || self.drag.is_some() || !self.gesture.is_empty() {
            return false;
        }
        let Some(index) = self.page_at((x, y)) else {
            return false;
        };
        let rect = self.page_bounds(index as usize);
        let point = (
            (x - rect.left) / (rect.right - rect.left),
            (y - rect.top) / (rect.bottom - rect.top),
        );
        if self.doc.as_ref().is_some_and(|doc| doc.index == index)
            && (self.selection_contains(point) || self.highlight_handle(point).is_some())
        {
            return false;
        }
        let tolerance = self.hit_tolerance(rect);
        self.doc
            .as_mut()
            .is_some_and(|doc| doc.has_link_at(index, point, tolerance))
    }

    fn point(&self, lparam: LPARAM, clamp: bool) -> Option<Point> {
        let (x, y) = mouse_point(lparam);
        let r = self.page_rect;
        if self.doc.is_none() || r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let point = (
            (x - r.left) / (r.right - r.left),
            (y - r.top) / (r.bottom - r.top),
        );
        if clamp {
            Some((point.0.clamp(0.0, 1.0), point.1.clamp(0.0, 1.0)))
        } else if x >= self.viewport().left
            && x < self.viewport().right
            && y >= self.viewport().top
            && y < self.viewport().bottom
            && (0.0..=1.0).contains(&point.0)
            && (0.0..=1.0).contains(&point.1)
        {
            Some(point)
        } else {
            None
        }
    }

    fn highlight_handle(&self, point: Point) -> Option<HighlightEdge> {
        let (_, (a, b)) = self.selected_highlight?;
        let rect = self.page_rect;
        let radius = 6.0 * self.dpi;
        let dx = (point.0 - (a.0 + b.0) / 2.0).abs() * (rect.right - rect.left);
        let top = (point.1 - a.1).abs() * (rect.bottom - rect.top);
        let bottom = (point.1 - b.1).abs() * (rect.bottom - rect.top);
        (dx <= radius && top.min(bottom) <= radius).then_some(if top <= bottom {
            HighlightEdge::Top
        } else {
            HighlightEdge::Bottom
        })
    }

    fn selection_contains(&self, point: Point) -> bool {
        self.selection.as_ref().is_some_and(|(_, (a, b))| {
            point.0 >= a.0 && point.0 <= b.0 && point.1 >= a.1 && point.1 <= b.1
        })
    }

    fn hit_tolerance(&self, r: D2D_RECT_F) -> Point {
        (
            7.0 * self.dpi / (r.right - r.left),
            7.0 * self.dpi / (r.bottom - r.top),
        )
    }

    fn exceeds_click_distance(&self, start: Point, end: Point) -> bool {
        let r = self.page_rect;
        let dx = (end.0 - start.0) * (r.right - r.left);
        let dy = (end.1 - start.1) * (r.bottom - r.top);
        dx.abs().max(dy.abs()) > 4.0 * self.dpi
    }

    fn highlight_bounds(&self, start: Point, end: Point) -> (Point, Point) {
        let (top, bottom) = self.highlight_band;
        ((start.0.min(end.0), top), (start.0.max(end.0), bottom))
    }

    fn preview(&self) -> Option<Preview<'_>> {
        if let Some(drag) = &self.drag {
            let (a, b) = drag.translated();
            return Some(Preview::Selection(a, b, self.selected_highlight.is_some()));
        }
        if self.gesture.len() < 2 {
            if let Some((_, (a, b))) = &self.selection {
                return Some(Preview::Selection(*a, *b, false));
            }
            return self
                .selected_highlight
                .map(|(_, (a, b))| Preview::Selection(a, b, true));
        }
        let (a, b) = (self.gesture[0], *self.gesture.last()?);
        match self.tool {
            READ => Some(Preview::Selection(
                (a.0.min(b.0), a.1.min(b.1)),
                (a.0.max(b.0), a.1.max(b.1)),
                false,
            )),
            SKETCH | SIGN => Some(Preview::Ink(Cow::Borrowed(&self.gesture), self.ink_color())),
            SHAPE => Some(Preview::Ink(
                Cow::Owned(SHAPES[self.shape].1.points(a, b, self.size)),
                self.ink_color(),
            )),
            HIGHLIGHT => {
                let (a, b) = self.highlight_bounds(a, b);
                Some(Preview::Box(a, b, true))
            }
            PNG => Some(Preview::Box(a, self.signature_end(a, b), false)),
            _ => None,
        }
    }

    fn signature_end(&self, a: Point, b: Point) -> Point {
        let Some(image) = self.signature.as_ref().filter(|_| self.tool == PNG) else {
            return b;
        };
        let ratio = image.height() as f32 * self.size.0 / (image.width() as f32 * self.size.1);
        let limit_x = if b.0 >= a.0 { 1.0 - a.0 } else { a.0 };
        let limit_y = if b.1 >= a.1 { 1.0 - a.1 } else { a.1 };
        let w = (b.0 - a.0)
            .abs()
            .min((b.1 - a.1).abs() / ratio)
            .min(limit_x)
            .min(limit_y / ratio);
        (
            a.0 + w.copysign(b.0 - a.0),
            a.1 + (w * ratio).copysign(b.1 - a.1),
        )
    }

    fn begin_text(&mut self, hwnd: HWND, point: Point) {
        self.text_at = Some(point);
        self.position_editor();
        self.sync(hwnd);
        unsafe {
            let _ = SetFocus(self.editor);
        }
    }

    fn click_form(&mut self, hwnd: HWND, field: forms::Field) -> Result<()> {
        use forms::Control;
        match field.control {
            Control::Text {
                value,
                multiline,
                password,
            } => {
                let style = if multiline {
                    ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
                } else {
                    ES_AUTOHSCROLL
                } | if password && !multiline {
                    ES_PASSWORD
                } else {
                    0
                };
                let editor_value = if multiline {
                    forms::normalize_lines(&value).replace('\n', "\r\n")
                } else {
                    value.clone()
                };
                let window = unsafe {
                    CreateWindowExW(
                        WS_EX_CLIENTEDGE,
                        w!("EDIT"),
                        PCWSTR(wide(&editor_value).as_ptr()),
                        WS_CHILD | WS_TABSTOP | WINDOW_STYLE(style as u32),
                        0,
                        0,
                        0,
                        0,
                        hwnd,
                        None,
                        GetModuleHandleW(None)?,
                        None,
                    )?
                };
                self.form_edit = Some(FormEdit {
                    window,
                    index: field.index,
                    bounds: field.bounds,
                    original: editor_value,
                    multiline,
                });
                self.position_editor();
                unsafe {
                    SendMessageW(window, WM_SETFONT, WPARAM(self.font.0 as usize), LPARAM(1));
                    let _ = ShowWindow(window, SW_SHOW);
                    let _ = SetFocus(window);
                    SendMessageW(
                        window,
                        windows::Win32::UI::Controls::EM_SETSEL,
                        WPARAM(0),
                        LPARAM(-1),
                    );
                }
            }
            Control::Choice(options) => {
                let (a, b) = self.form_rect(field.bounds);
                let mut anchor = POINT {
                    x: a.x.max(0),
                    y: b.y.min(self.viewport().bottom as i32),
                };
                let picked = unsafe {
                    let _ = ClientToScreen(hwnd, &mut anchor);
                    let menu = CreatePopupMenu()?;
                    let result = (|| -> Result<i32> {
                        for (i, option) in options.iter().enumerate() {
                            let label = option.label().map_or("", String::as_str);
                            let label = if label.is_empty() {
                                self.language.text(("(Kosong)", "(Empty)")).to_owned()
                            } else {
                                label.replace('&', "&&").replace(['\r', '\n', '\t'], " ")
                            };
                            let checked = if option.is_set() {
                                MF_CHECKED
                            } else {
                                MF_UNCHECKED
                            };
                            AppendMenuW(
                                menu,
                                MF_STRING | checked,
                                i + 1,
                                PCWSTR(wide(&label).as_ptr()),
                            )?;
                        }
                        Ok(TrackPopupMenuEx(
                            menu,
                            (TPM_RETURNCMD | TPM_NONOTIFY).0,
                            anchor.x,
                            anchor.y,
                            hwnd,
                            None,
                        )
                        .0)
                    })();
                    let _ = DestroyMenu(menu);
                    result?
                };
                if let Ok(i) = usize::try_from(picked - 1)
                    && let Some(option) = options.get(i)
                    && !option.is_set()
                    && let Some(doc) = self.doc.as_mut()
                {
                    doc.fill(field.index, forms::Value::Choice(option.index() as i32))?;
                    self.refresh(hwnd)?;
                }
            }
            Control::Checkbox => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.fill(field.index, forms::Value::Toggle)?;
                    self.refresh(hwnd)?;
                }
            }
            Control::ReadOnly => {
                self.notice = Some(
                    self.language
                        .text(("Kolom ini hanya-baca.", "This field is read-only."))
                        .into(),
                );
            }
        }
        Ok(())
    }

    fn finish_form(&mut self, hwnd: HWND, commit: bool) -> Result<()> {
        let Some(edit) = &self.form_edit else {
            return Ok(());
        };
        let mut changed = false;
        if commit {
            let len = unsafe { GetWindowTextLengthW(edit.window) }.max(0) as usize;
            let mut buffer = vec![0; len + 1];
            let count = unsafe { GetWindowTextW(edit.window, &mut buffer) } as usize;
            let text = String::from_utf16_lossy(&buffer[..count]);
            if text != edit.original
                && let Some(doc) = self.doc.as_mut()
            {
                doc.fill(edit.index, forms::Value::Text(text))?;
                changed = true;
            }
        }
        let edit = self.form_edit.take().unwrap();
        unsafe {
            DestroyWindow(edit.window)?;
            let _ = SetFocus(hwnd);
        }
        if changed {
            self.refresh(hwnd)?;
        }
        self.sync(hwnd);
        Ok(())
    }
    fn place_text(&mut self, hwnd: HWND) -> Result<()> {
        let Some(point) = self.text_at else {
            return Ok(());
        };
        let mut buffer = [0; 513];
        let len = unsafe { GetWindowTextW(self.editor, &mut buffer) } as usize;
        let text = String::from_utf16_lossy(&buffer[..len]);
        if text.trim().is_empty() {
            unsafe {
                let _ = SetFocus(self.editor);
            }
            return Ok(());
        }
        if !text.chars().all(|c| matches!(c, ' '..='~' | ' '..='ÿ')) {
            return Err(Message((
                "Gunakan karakter Latin dasar untuk teks PDF.",
                "Use basic Latin characters for PDF text.",
            ))
            .into());
        }
        self.add(hwnd, Mark::Text(point, text, self.ink_color()))?;
        unsafe { SetWindowTextW(self.editor, w!(""))? };
        self.command(hwnd, READ)
    }

    fn add(&mut self, hwnd: HWND, mark: Mark) -> Result<()> {
        self.notice = None;
        if let Some(doc) = self.doc.as_mut() {
            let bounds = match &mark {
                Mark::Highlight(a, b) => Some((*a, *b)),
                _ => None,
            };
            let id = doc.add(mark)?;
            if let Some(bounds) = bounds {
                self.selected_highlight = Some((id, bounds));
            }
            self.refresh(hwnd)?;
        }
        Ok(())
    }

    fn finish_gesture(&mut self, hwnd: HWND, end: Point) -> Result<()> {
        let mut points = std::mem::take(&mut self.gesture);
        let Some(&start) = points.first() else {
            return Ok(());
        };
        points.push(end);
        match self.tool {
            READ => {
                if !self.area_dragged
                    && !self.exceeds_click_distance(start, end)
                    && let Some(link) = self.doc.as_mut().and_then(|doc| doc.link_at(start))
                {
                    self.select_page(link.page);
                    self.jump_to_page(link.page, link.top);
                    return self.update_view(hwnd);
                }
                self.selection = self
                    .doc
                    .as_ref()
                    .and_then(|doc| doc.select_area(start, end));
            }
            SKETCH | SIGN if points.windows(2).any(|pair| pair[0] != pair[1]) => self.add(
                hwnd,
                Mark::Ink(
                    points,
                    (self.tool == SIGN).then_some(self.signature_group),
                    self.ink_color(),
                ),
            )?,
            SHAPE
                if ((end.0 - start.0) * self.size.0).hypot((end.1 - start.1) * self.size.1)
                    >= 1.0 =>
            {
                let shape = SHAPES[self.shape].1.points(start, end, self.size);
                self.add(hwnd, Mark::Ink(shape, None, self.ink_color()))?;
            }
            HIGHLIGHT if (start.0 - end.0).abs() * self.size.0 >= 1.0 => {
                let (a, b) = self.highlight_bounds(start, end);
                self.add(hwnd, Mark::Highlight(a, b))?;
            }
            PNG => self.place_signature(hwnd, start, end)?,
            _ => {}
        }
        repaint(hwnd);
        Ok(())
    }

    fn place_signature(&mut self, hwnd: HWND, start: Point, end: Point) -> Result<()> {
        let end = self.signature_end(start, end);
        if (end.0 - start.0).abs() < 0.002 || (end.1 - start.1).abs() < 0.002 {
            return Ok(());
        }
        if let Some(image) = self.signature.take() {
            self.tool = READ;
            self.add(hwnd, Mark::Signature(start, end, image))?;
        }
        Ok(())
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn mouse_point(lparam: LPARAM) -> Point {
    (
        f32::from(lparam.0 as i16),
        f32::from((lparam.0 >> 16) as i16),
    )
}

fn repaint(hwnd: HWND) {
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

enum FileKind {
    Pdf,
    Save,
    Png,
}

fn choose_file(
    hwnd: HWND,
    kind: FileKind,
    name: Option<&str>,
    language: Language,
) -> Result<Option<PathBuf>> {
    let mut buffer = vec![0_u16; 32768];
    if let Some(name) = name {
        let name = wide(name);
        buffer[..name.len()].copy_from_slice(&name);
    }
    let (label, extension) = match kind {
        FileKind::Pdf | FileKind::Save => (
            (
                "Dokumen PDF (*.pdf)\0*.pdf\0",
                "PDF documents (*.pdf)\0*.pdf\0",
            ),
            w!("pdf"),
        ),
        FileKind::Png => (
            ("Gambar PNG (*.png)\0*.png\0", "PNG images (*.png)\0*.png\0"),
            w!("png"),
        ),
    };
    let filter = wide(language.text(label));
    let save = matches!(kind, FileKind::Save);
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        lpstrDefExt: extension,
        Flags: OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | if save {
                OFN_OVERWRITEPROMPT | OFN_NOREADONLYRETURN
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    unsafe {
        let selected = if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        };
        if !selected.as_bool() {
            let error = CommDlgExtendedError();
            return if error.0 == 0 {
                Ok(None)
            } else {
                let message = language.text(("Dialog file gagal", "File dialog failed"));
                Err(format!("{message} (0x{:X}).", error.0).into())
            };
        }
    }
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&buffer[..end]))))
}

fn error_text(language: Language, error: &(dyn std::error::Error + 'static)) -> String {
    match error.downcast_ref::<Message>() {
        Some(message) => language.text(message.0).into(),
        None => error.to_string(),
    }
}

fn show_error(hwnd: HWND, language: Language, error: &(dyn std::error::Error + 'static)) {
    let message = wide(&error_text(language, error));
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(message.as_ptr()),
            w!("HubbyPDF"),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn show_release_notes(hwnd: HWND, language: Language, notes: &str, updated: bool) {
    let title = if updated {
        format!(
            "{} {}",
            language.text((
                "HubbyPDF diperbarui ke versi",
                "HubbyPDF updated to version"
            )),
            changelog::CURRENT
        )
    } else {
        language
            .text(("Riwayat update HubbyPDF", "HubbyPDF update history"))
            .into()
    };
    let title = wide(&title);
    let notes = wide(notes);
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(notes.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn dropped_pdf(drop: HDROP) -> Result<PathBuf> {
    let path = unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        let path = (0..count).find_map(|index| {
            let length = DragQueryFileW(drop, index, None);
            if length == 0 {
                return None;
            }
            let mut buffer = vec![0; length as usize + 1];
            let copied = DragQueryFileW(drop, index, Some(&mut buffer));
            if copied != length {
                return None;
            }
            let path = PathBuf::from(OsString::from_wide(&buffer[..copied as usize]));
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
                .then_some(path)
        });
        DragFinish(drop);
        path
    };
    path.ok_or_else(|| {
        Message((
            "Seret file PDF ke jendela ini.",
            "Drop a PDF file onto this window.",
        ))
        .into()
    })
}

fn process_message(
    app: &mut App,
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Result<bool> {
    match message {
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            app.contrast = chrome::high_contrast();
            app.apply_theme(hwnd);
        }
        WM_ENTERSIZEMOVE => {
            app.resizing = true;
            return Ok(true);
        }
        WM_EXITSIZEMOVE => {
            app.resizing = false;
            app.refresh(hwnd)?;
        }
        WM_DPICHANGED => {
            let rect = unsafe { &*(lparam.0 as *const RECT) };
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
            }
            app.canvas = None;
            app.update_fonts(hwnd);
            app.resize(hwnd)?;
        }
        WM_SIZE if !app.status.is_invalid() => {
            app.resize(hwnd)?;
            return Ok(true);
        }
        WM_VSCROLL if !app.scrollbar.is_invalid() && lparam.0 == app.scrollbar.0 as isize => {
            app.scroll_from_bar(hwnd, SCROLLBAR_COMMAND(i32::from(wparam.0 as u16)))?;
            return Ok(true);
        }
        WM_COMMAND if wparam.0 as u16 == ZOOM_PICKER => app.show_zoom_menu(hwnd)?,
        WM_COMMAND if wparam.0 as u16 == PAGE_PICKER => {
            let event = (wparam.0 >> 16) as u32;
            let dropped = unsafe {
                SendMessageW(app.page_picker, CB_GETDROPPEDSTATE, WPARAM(0), LPARAM(0)).0 != 0
            };
            if (event == CBN_SELENDOK || event == CBN_SELCHANGE && !dropped)
                && let Some(index) = page_picker::selection(app.page_picker)
            {
                app.go_to_page(hwnd, index)?;
            }
            return Ok(true);
        }
        WM_COMMAND if wparam.0 as u16 >= OPEN => app.command(hwnd, wparam.0 as u16)?,
        WM_CLOSE => app.command(hwnd, EXIT)?,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            unsafe {
                BeginPaint(hwnd, &mut paint);
            }
            if let Some(canvas) = &app.canvas {
                let system_background = app.contrast.then(|| {
                    let sys = unsafe { GetSysColor(COLOR_BTNFACE) };
                    canvas::color(
                        (sys & 255) as f32 / 255.0,
                        ((sys >> 8) & 255) as f32 / 255.0,
                        ((sys >> 16) & 255) as f32 / 255.0,
                        1.0,
                    )
                });
                if canvas
                    .draw(Scene {
                        page: app.page_rect,
                        has_document: app.doc.is_some(),
                        viewport: app.viewport(),
                        dpi: app.dpi,
                        language: app.language,
                        system_background,
                        dark: app.dark,
                        toolbar_dividers: &app.toolbar_dividers,
                        preview: app.preview(),
                    })
                    .is_err()
                {
                    app.canvas = None;
                    if let Err(error) = app.refresh(hwnd) {
                        app.notice = Some(error_text(app.language, error.as_ref()));
                        app.sync(hwnd);
                    }
                }
            }
            unsafe {
                let _ = EndPaint(hwnd, &paint);
            }
            return Ok(true);
        }
        WM_LBUTTONDOWN => {
            app.finish_form(hwnd, true)?;
            if let Some(index) = app.page_at(mouse_point(lparam))
                && app.select_page(index)
            {
                app.update_active_page();
                repaint(hwnd);
            }
            if let Some(point) = app.point(lparam, false) {
                if app.tool == ERASE {
                    let tolerance = app.hit_tolerance(app.page_rect);
                    if let Some(doc) = app.doc.as_mut()
                        && doc.erase_at(point, tolerance)?
                    {
                        app.notice = None;
                        app.refresh(hwnd)?;
                    }
                } else if let Some(edge) = app.highlight_handle(point)
                    && let Some((id, bounds)) = app.selected_highlight
                {
                    app.drag = Some(Drag {
                        ids: vec![id],
                        start: point,
                        bounds,
                        delta: (0.0, 0.0),
                        edge: Some(edge),
                    });
                    unsafe { SetCapture(hwnd) };
                } else if app.tool == TEXT {
                    app.begin_text(hwnd, point);
                } else if app.tool == READ {
                    if app.selection_contains(point)
                        && let Some((ids, bounds)) = &app.selection
                    {
                        app.drag = Some(Drag {
                            ids: ids.clone(),
                            bounds: *bounds,
                            start: point,
                            delta: (0.0, 0.0),
                            edge: None,
                        });
                        unsafe {
                            SetCapture(hwnd);
                        }
                        return Ok(true);
                    }
                    app.selection = None;
                    app.selected_highlight = None;
                    app.notice = None;
                    if let Some(doc) = &app.doc
                        && let Some(field) = doc.form_at(point)?
                    {
                        app.click_form(hwnd, field)?;
                        app.sync(hwnd);
                        repaint(hwnd);
                        return Ok(true);
                    }
                    let tolerance = app.hit_tolerance(app.page_rect);
                    if let Some((ids, bounds)) =
                        app.doc.as_ref().and_then(|doc| doc.hit(point, tolerance))
                    {
                        if app.doc.as_ref().is_some_and(|doc| doc.is_highlight(ids[0])) {
                            app.selected_highlight = Some((ids[0], bounds));
                        }
                        app.drag = Some(Drag {
                            ids,
                            start: point,
                            bounds,
                            delta: (0.0, 0.0),
                            edge: None,
                        });
                        unsafe {
                            SetCapture(hwnd);
                        }
                    } else {
                        app.gesture = vec![point];
                        app.area_dragged = false;
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                    repaint(hwnd);
                } else {
                    if app.tool == HIGHLIGHT
                        && let Some(doc) = &app.doc
                    {
                        app.highlight_band = doc.highlight_band(point)?;
                    }
                    app.selected_highlight = None;
                    app.gesture.clear();
                    app.gesture.push(point);
                    unsafe {
                        SetCapture(hwnd);
                    }
                    repaint(hwnd);
                }
            }
        }
        WM_MOUSEMOVE if app.drag.is_some() => {
            if let Some(point) = app.point(lparam, true)
                && let Some(drag) = app.drag.as_mut()
            {
                drag.update(point);
                repaint(hwnd);
            }
            return Ok(true);
        }
        WM_LBUTTONUP if app.drag.is_some() => {
            let point = app.point(lparam, true);
            if let Some(mut drag) = app.drag.take() {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some(point) = point
                    && let Some(doc) = app.doc.as_mut()
                {
                    drag.update(point);
                    let bounds = drag.translated();
                    match drag.edge {
                        Some(HighlightEdge::Top) => {
                            doc.resize_highlight(drag.ids[0], (drag.delta.1, 0.0))?
                        }
                        Some(HighlightEdge::Bottom) => {
                            doc.resize_highlight(drag.ids[0], (0.0, drag.delta.1))?
                        }
                        None => {
                            app.selection = Some((drag.ids.clone(), bounds));
                            doc.move_mark(drag.ids, drag.delta)?;
                        }
                    }
                    if let Some((_, selected)) = &mut app.selected_highlight {
                        *selected = bounds;
                    }
                    app.refresh(hwnd)?;
                }
            }
            repaint(hwnd);
        }
        WM_MOUSEMOVE if !app.gesture.is_empty() => {
            if let Some(point) = app.point(lparam, true) {
                if app.tool == READ && app.exceeds_click_distance(app.gesture[0], point) {
                    app.area_dragged = true;
                }
                if matches!(app.tool, READ | HIGHLIGHT | PNG | SHAPE) {
                    app.gesture.truncate(1);
                }
                if app.gesture.last() != Some(&point) {
                    app.gesture.push(point);
                }
                repaint(hwnd);
            }
            return Ok(true);
        }
        WM_LBUTTONUP if !app.gesture.is_empty() => {
            if app.tool == READ && app.point(lparam, false).is_none() {
                app.area_dragged = true;
            }
            let result = app
                .point(lparam, true)
                .map_or(Ok(()), |end| app.finish_gesture(hwnd, end));
            unsafe {
                let _ = ReleaseCapture();
            }
            result?;
        }
        WM_CAPTURECHANGED => {
            app.gesture.clear();
            app.drag = None;
            repaint(hwnd);
            return Ok(true);
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if app.doc.is_some() => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            if key_down(VK_CONTROL) {
                app.command(hwnd, if delta > 0.0 { ZOOM_IN } else { ZOOM_OUT })?;
            } else if message == WM_MOUSEHWHEEL || key_down(VK_SHIFT) {
                let direction = if message == WM_MOUSEHWHEEL {
                    -delta
                } else {
                    delta
                };
                app.scroll_by(hwnd, direction * 64.0 * app.dpi, 0.0)?;
                return Ok(true);
            } else {
                app.scroll_by(hwnd, 0.0, f64::from(-delta * 64.0 * app.dpi))?;
                return Ok(true);
            }
        }
        _ => return Ok(false),
    }
    if unsafe { IsWindow(hwnd) }.as_bool() {
        app.sync(hwnd);
    }
    Ok(true)
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_SETCURSOR && wparam.0 == hwnd.0 as usize && lparam.0 as u16 == HTCLIENT as u16
    {
        let mut cursor = POINT::default();
        let over_link = unsafe {
            GetCursorPos(&mut cursor).is_ok()
                && ScreenToClient(hwnd, &mut cursor).as_bool()
                && APP.with(|state| {
                    state.try_borrow_mut().ok().is_some_and(|mut state| {
                        state.as_mut().is_some_and(|app| {
                            app.over_pdf_link((cursor.x as f32, cursor.y as f32))
                        })
                    })
                })
        };
        if over_link && let Ok(hand) = unsafe { LoadCursorW(None, IDC_HAND) } {
            unsafe { SetCursor(hand) };
            return LRESULT(1);
        }
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    if message == WM_SYNC_ZOOM_LABEL {
        let current = APP.with(|state| {
            state.try_borrow().ok().and_then(|state| {
                state
                    .as_ref()
                    .map(|app| (app.zoom_picker, app.zoom, app.language))
            })
        });
        if let Some((button, zoom, language)) = current {
            let label = match zoom {
                Zoom::Window => format!("{}  ▾", language.text(FIT_LABEL)),
                Zoom::Width => format!("{}  ▾", language.text(FIT_WIDTH_LABEL)),
                Zoom::Percent(level) => format!("{level}%  ▾"),
            };
            unsafe {
                let _ = SetWindowTextW(button, PCWSTR(wide(&label).as_ptr()));
            }
            repaint(button);
        }
        return LRESULT(0);
    }
    if message == update::WM_UPDATE_CHECKED {
        let language = APP.with(|state| {
            let state = state.try_borrow().ok()?;
            state.as_ref().map(|app| app.language)
        });
        if let Some(language) = language {
            update::report(hwnd, language, wparam.0 != 0, lparam.0);
        }
        return LRESULT(0);
    }
    if message == WM_GETMINMAXINFO {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = 435 * dpi / 96;
        info.ptMinTrackSize.y = 360 * dpi / 96;
        return LRESULT(0);
    }
    if message == WM_DRAWITEM {
        let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
        APP.with(|state| {
            if let Ok(state) = state.try_borrow()
                && let Some(app) = state.as_ref()
            {
                if item.CtlID == PAGE_PICKER as u32 {
                    if let Some(doc) = &app.doc {
                        page_picker::draw(item, doc, app.language, app.dpi, app.dark, app.contrast);
                    }
                } else {
                    chrome::draw_button(
                        item,
                        app.tool == item.CtlID as u16 || (item.CtlID == THEME as u32 && app.dark),
                        item.hwndItem == app.open_button,
                        app.dpi,
                        app.contrast,
                        app.dark,
                        app.icon_font,
                        match item.CtlID as u16 {
                            TEXT => Some(COLORS[app.colors[0]].1),
                            SKETCH => Some(COLORS[app.colors[1]].1),
                            SIGN => Some(COLORS[app.colors[2]].1),
                            SHAPE => Some(COLORS[app.colors[3]].1),
                            _ => None,
                        },
                    );
                }
            }
        });
        return LRESULT(1);
    }
    if matches!(message, WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT) {
        let dc = HDC(wparam.0 as *mut _);
        // WM_CTLCOLOR can arrive during another update while App is already borrowed.
        let colors = PAINT_COLORS.with(Cell::get);
        let (brush, background) = if message == WM_CTLCOLOREDIT {
            (colors.editor, colors.editor_background)
        } else {
            (colors.status, colors.background)
        };
        unsafe {
            if brush.is_invalid() {
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            SetTextColor(dc, colors.foreground);
            SetBkColor(dc, background);
            return LRESULT(brush.0 as isize);
        }
    }
    if message == WM_DESTROY {
        unsafe {
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }
    // Release the drop handle even if a modal dialog has already borrowed App.
    let dropped = (message == WM_DROPFILES).then(|| dropped_pdf(HDROP(wparam.0 as *mut _)));
    let handled = APP.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        let Some(app) = state.as_mut() else {
            return false;
        };
        let result = if let Some(path) = dropped {
            path.and_then(|path| {
                app.finish_form(hwnd, true)?;
                app.notice = None;
                if app.discard_allowed(hwnd) {
                    app.open(hwnd, path)?;
                }
                app.sync(hwnd);
                Ok(true)
            })
        } else {
            process_message(app, hwnd, message, wparam, lparam)
        };
        match result {
            Ok(handled) => handled,
            Err(error) => {
                app.notice = Some(error_text(app.language, error.as_ref()));
                app.sync(hwnd);
                repaint(hwnd);
                if message != WM_SIZE {
                    show_error(hwnd, app.language, error.as_ref());
                }
                true
            }
        }
    });
    if handled || message == WM_DROPFILES {
        LRESULT(0)
    } else {
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }
}

fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

fn keyboard(hwnd: HWND, message: &MSG) -> bool {
    if !matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return false;
    }
    APP.with(|state| {
        let mut state = state.borrow_mut();
        let Some(app) = state.as_mut() else {
            return false;
        };
        let ctrl = key_down(VK_CONTROL);
        let editing = message.hwnd == app.editor;
        let key = VIRTUAL_KEY(message.wParam.0 as u16);
        if let Some(edit) = &app.form_edit
            && message.hwnd == edit.window
        {
            let close = key == VK_ESCAPE
                || !ctrl
                    && (key == VK_TAB
                        || key == VK_RETURN && !(edit.multiline && key_down(VK_SHIFT)));
            if close {
                if let Err(error) = app.finish_form(hwnd, key != VK_ESCAPE) {
                    show_error(hwnd, app.language, error.as_ref());
                }
                return true;
            }
            if !(ctrl && key == VIRTUAL_KEY(0x53) && key_down(VK_SHIFT)) {
                return false;
            }
        }
        if message.message == WM_SYSKEYDOWN {
            let id = match key.0 {
                0x46 => MENU_FILE,
                0x54 if app.language == Language::English => MENU_TOOLS,
                0x54 | 0x56 => MENU_VIEW,
                0x41 => MENU_TOOLS,
                0x42 | 0x4C => MENU_LANGUAGE,
                _ => return false,
            };
            if let Err(error) = app.show_menu(hwnd, id) {
                show_error(hwnd, app.language, error.as_ref());
            }
            if unsafe { IsWindow(hwnd) }.as_bool() {
                app.sync(hwnd);
            }
            return true;
        }
        let toolbar_command = app
            .toolbar
            .iter()
            .chain(&app.menu_buttons)
            .find(|(_, button)| *button == message.hwnd)
            .map(|(id, _)| *id);
        if key == VK_TAB && !ctrl {
            let order: Vec<_> = app
                .menu_buttons
                .iter()
                .chain(&app.toolbar)
                .map(|(_, button)| *button)
                .chain([
                    app.editor,
                    app.open_button,
                    app.page_picker,
                    app.zoom_picker,
                ])
                .filter(|control| unsafe {
                    IsWindowVisible(*control).as_bool() && IsWindowEnabled(*control).as_bool()
                })
                .collect();
            if !order.is_empty() {
                let current = order.iter().position(|control| *control == message.hwnd);
                let next = if key_down(VK_SHIFT) {
                    current.map_or(order.len() - 1, |i| (i + order.len() - 1) % order.len())
                } else {
                    current.map_or(0, |i| (i + 1) % order.len())
                };
                unsafe {
                    let _ = SetFocus(order[next]);
                }
            }
            return true;
        }
        if message.hwnd == app.zoom_picker && key == VK_RETURN && !ctrl {
            if let Err(error) = app.show_zoom_menu(hwnd) {
                show_error(hwnd, app.language, error.as_ref());
            }
            app.sync(hwnd);
            return true;
        }
        if message.hwnd == app.page_picker && !ctrl {
            return false;
        }
        let command = match (key, ctrl, editing) {
            (VIRTUAL_KEY(0x4F), true, _) => OPEN,
            (VIRTUAL_KEY(0x53), true, _) if key_down(VK_SHIFT) => SAVE,
            (VIRTUAL_KEY(0x5A), true, false) => UNDO,
            (VIRTUAL_KEY(0x30) | VK_NUMPAD0, true, false) => FIT,
            (VIRTUAL_KEY(0x32) | VK_NUMPAD2, true, false) => FIT_WIDTH,
            (VK_OEM_PLUS | VK_ADD, true, false) => ZOOM_IN,
            (VK_OEM_MINUS | VK_SUBTRACT, true, false) => ZOOM_OUT,
            (VK_PRIOR, false, false) => PREVIOUS,
            (VK_NEXT, false, false) => NEXT,
            (VK_ESCAPE, false, _) => READ,
            (VK_RETURN, false, _)
                if toolbar_command.is_some() || message.hwnd == app.open_button =>
            {
                toolbar_command.unwrap_or(OPEN)
            }
            (VK_RETURN, false, _) if app.tool == TEXT || app.tool == PNG => {
                let rect = app.page_rect;
                let at = (
                    ((app.width as f32 / 2.0 - rect.left) / (rect.right - rect.left))
                        .clamp(0.0, 1.0),
                    (((app.viewport().top + app.viewport().bottom) / 2.0 - rect.top)
                        / (rect.bottom - rect.top))
                        .clamp(0.0, 1.0),
                );
                let action = if app.tool == TEXT {
                    if app.text_at.is_none() {
                        app.begin_text(hwnd, at);
                        Ok(())
                    } else {
                        app.place_text(hwnd)
                    }
                } else {
                    app.place_signature(hwnd, at, (at.0 + 0.25, at.1 + 0.25))
                };
                if let Err(error) = action {
                    show_error(hwnd, app.language, error.as_ref());
                }
                app.sync(hwnd);
                return true;
            }
            (VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT, false, false) if app.doc.is_some() => {
                let step = 50.0 * app.dpi;
                let (x, y) = match key {
                    VK_UP => (0.0, -step),
                    VK_DOWN => (0.0, step),
                    VK_LEFT => (step, 0.0),
                    _ => (-step, 0.0),
                };
                if let Err(error) = app.scroll_by(hwnd, x, f64::from(y)) {
                    show_error(hwnd, app.language, error.as_ref());
                    app.sync(hwnd);
                }
                return true;
            }
            _ => return false,
        };
        if let Err(error) = app.command(hwnd, command) {
            show_error(hwnd, app.language, error.as_ref());
        }
        if unsafe { IsWindow(hwnd) }.as_bool() {
            app.sync(hwnd);
        }
        true
    })
}

fn load_pdfium(folder: &Path, language: Language) -> Result<Pdfium> {
    let dll = folder.join("pdfium.dll");
    Ok(Pdfium::new(Pdfium::bind_to_library(&dll).map_err(
        |error| {
            format!(
                "{} {}. {error}",
                language.text(("PDFium gagal dimuat dari", "Could not load PDFium from")),
                dll.display()
            )
        },
    )?))
}

fn populate_recent_menu(menu: HMENU, paths: &[PathBuf], language: Language) -> Result<()> {
    unsafe {
        for index in (0..GetMenuItemCount(menu)).rev() {
            DeleteMenu(menu, index as u32, MF_BYPOSITION)?;
        }
        if paths.is_empty() {
            let label = language.text(("Belum ada riwayat", "No recent PDFs"));
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(wide(label).as_ptr()))?;
        }
        for (index, path) in paths.iter().enumerate() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let folder = path.parent().unwrap_or(Path::new("")).to_string_lossy();
            let label = format!(
                "{}  ({})",
                compact_menu_text(&name, 48),
                compact_menu_text(&folder, 40),
            )
            .replace('&', "&&");
            AppendMenuW(
                menu,
                MF_STRING,
                usize::from(FIRST_RECENT_PDF) + index,
                PCWSTR(wide(&label).as_ptr()),
            )?;
        }
    }
    Ok(())
}

fn compact_menu_text(text: &str, limit: usize) -> Cow<'_, str> {
    match text.char_indices().rev().nth(limit - 1) {
        Some((offset, _)) if offset > 0 => format!("…{}", &text[offset..]).into(),
        _ => text.into(),
    }
}

fn make_menu(language: Language) -> Result<HMENU> {
    unsafe {
        let menu = CreateMenu()?;
        for ((_, label), commands) in
            MENU_BUTTONS
                .iter()
                .zip([FILE_COMMANDS, VIEW_COMMANDS, TOOLS, LANGUAGES])
        {
            let child = CreatePopupMenu()?;
            for &(id, name) in commands {
                AppendMenuW(
                    child,
                    MF_STRING,
                    id as usize,
                    PCWSTR(wide(language.text(name)).as_ptr()),
                )?;
                if id == OPEN {
                    let recent = CreatePopupMenu()?;
                    let label = language.text(("PDF &terakhir dibuka", "&Recent PDFs"));
                    if let Err(error) = AppendMenuW(
                        child,
                        MF_POPUP,
                        recent.0 as usize,
                        PCWSTR(wide(label).as_ptr()),
                    ) {
                        let _ = DestroyMenu(recent);
                        return Err(error.into());
                    }
                }
            }
            AppendMenuW(
                menu,
                MF_POPUP,
                child.0 as usize,
                PCWSTR(wide(language.text(*label)).as_ptr()),
            )?;
        }
        Ok(menu)
    }
}

fn create_scrollbar(parent: HWND) -> Result<HWND> {
    Ok(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("SCROLLBAR"),
            w!(""),
            WS_CHILD | WS_CLIPSIBLINGS | WINDOW_STYLE(SBS_VERT as u32),
            0,
            0,
            0,
            0,
            parent,
            None,
            GetModuleHandleW(None)?,
            None,
        )?
    })
}

fn run(language: Language) -> Result<()> {
    let exe = std::env::current_exe()?;
    let engine = Box::leak(Box::new(load_pdfium(
        exe.parent().ok_or(Message((
            "Lokasi aplikasi tidak tersedia.",
            "The application location is unavailable.",
        )))?,
        language,
    )?));
    let instance = unsafe { GetModuleHandleW(None)? };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            hIcon: LoadIconW(instance, PCWSTR(1_usize as *const u16)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: w!("HubbyPdfWindow"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_win32().into());
        }
        let hwnd = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class.lpszClassName,
            w!("HubbyPDF"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            800,
            None,
            None,
            instance,
            None,
        )?;
        let mut app = App::new(engine, language);
        app.recent = RecentPdfs::load(chrome::preference_file("recent-pdfs.dat"));
        for &(id, _) in MENU_BUTTONS {
            let button = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                0,
                0,
                hwnd,
                HMENU(id as usize as *mut _),
                instance,
                None,
            )?;
            app.menu_buttons.push((id, button));
        }
        app.status = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTERIMAGE.0),
            0,
            0,
            0,
            0,
            hwnd,
            None,
            instance,
            None,
        )?;
        app.open_button = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            0,
            0,
            0,
            0,
            hwnd,
            HMENU(OPEN as usize as *mut _),
            instance,
            None,
        )?;
        app.editor = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            0,
            0,
            hwnd,
            None,
            instance,
            None,
        )?;
        app.zoom_picker = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            0,
            0,
            0,
            0,
            hwnd,
            HMENU(ZOOM_PICKER as usize as *mut _),
            instance,
            None,
        )?;
        app.page_picker = page_picker::create(hwnd)?;
        app.scrollbar = create_scrollbar(hwnd)?;
        app.scrollbar_skin = scrollbar::create(hwnd, app.scrollbar)?;
        for &(id, _, _) in chrome::TOOLS {
            let button = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                0,
                0,
                hwnd,
                HMENU(id as usize as *mut _),
                instance,
                None,
            )?;
            app.toolbar.push((id, button));
        }
        app.update_fonts(hwnd);
        SendMessageW(app.editor, EM_SETLIMITTEXT, WPARAM(512), LPARAM(0));
        app.set_language(language)?;
        app.resize(hwnd)?;
        if let Some(path) = std::env::args_os().nth(1) {
            if let Err(error) = app.open(hwnd, PathBuf::from(path)) {
                app.notice = Some(error_text(language, error.as_ref()));
            }
        }
        app.sync(hwnd);
        app.apply_theme(hwnd);
        let focus = if app.doc.is_none() {
            app.open_button
        } else {
            hwnd
        };
        APP.with(|state| *state.borrow_mut() = Some(app));
        let _ = ShowWindow(hwnd, SW_SHOW);
        if let Some(notes) = changelog::pending_notes() {
            show_release_notes(hwnd, language, &notes, true);
        }
        let _ = SetFocus(focus);
        update::check(hwnd, false);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(windows::core::Error::from_win32().into()),
                0 => break,
                _ if keyboard(hwnd, &message) => {}
                _ => {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
    }
    APP.with(|state| {
        if let Some(app) = state.borrow_mut().take() {
            unsafe {
                let _ = DeleteObject(app.font);
                let _ = DeleteObject(app.action_font);
                let _ = DeleteObject(app.icon_font);
                let _ = DestroyMenu(app.menu);
                PAINT_COLORS.with(|colors| colors.take().delete());
            }
        }
    });
    Ok(())
}

fn main() {
    let language = Language::load();
    if let Err(error) = run(language) {
        show_error(HWND::default(), language, error.as_ref());
    }
}

#[cfg(test)]
fn assert_scroll_at_edge(
    app: &mut App,
    hwnd: HWND,
    wheel: WPARAM,
    command: SCROLLBAR_COMMAND,
) -> Result<()> {
    let scroll_y = app.scroll_y;
    let button = app.toolbar[0].1;
    unsafe {
        let _ = ValidateRect(hwnd, None);
        let _ = ValidateRect(button, None);
    }
    for _ in 0..3 {
        process_message(app, hwnd, WM_MOUSEWHEEL, wheel, LPARAM(0))?;
        process_message(
            app,
            hwnd,
            WM_VSCROLL,
            WPARAM(command.0 as usize),
            LPARAM(app.scrollbar.0 as isize),
        )?;
    }
    assert_eq!(app.scroll_y, scroll_y);
    assert!(!unsafe { GetUpdateRect(hwnd, None, false) }.as_bool());
    assert!(!unsafe { GetUpdateRect(button, None, false) }.as_bool());
    Ok(())
}

#[cfg(test)]
fn verify_window_controls(engine: &'static Pdfium, source: &Path, links: &Path) -> Result<()> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt, ptr};
    use windows::Win32::{
        System::Memory::{GMEM_FIXED, GlobalAlloc},
        UI::Shell::DROPFILES,
    };

    unsafe {
        let instance = GetModuleHandleW(None)?;
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(""),
            WS_OVERLAPPED,
            0,
            0,
            1100,
            30,
            None,
            None,
            instance,
            None,
        )?;
        let button = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!(""),
            WS_CHILD | WINDOW_STYLE(BS_OWNERDRAW as u32),
            0,
            0,
            100,
            30,
            parent,
            HMENU(ZOOM_PICKER as usize as *mut _),
            instance,
            None,
        )?;
        let mut app = App::new(engine, Language::Indonesian);
        let recent_file = source.with_file_name("recent-pdfs-test.dat");
        if recent_file.exists() {
            std::fs::remove_file(&recent_file)?;
        }
        app.recent = RecentPdfs::load(Some(recent_file.clone()));
        app.zoom_picker = button;
        app.status = button;
        app.editor = button;
        app.open_button = button;
        app.page_picker = page_picker::create(parent)?;
        app.scrollbar = create_scrollbar(parent)?;
        app.scrollbar_skin = scrollbar::create(parent, app.scrollbar)?;
        for &(id, _, _) in chrome::TOOLS {
            let tool = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!(""),
                WS_CHILD | WINDOW_STYLE(BS_OWNERDRAW as u32),
                0,
                0,
                0,
                0,
                parent,
                HMENU(id as usize as *mut _),
                instance,
                None,
            )?;
            app.toolbar.push((id, tool));
        }
        app.update_fonts(parent);
        app.set_language(Language::Indonesian)?;
        app.open(parent, source.to_owned())?;
        page_picker::sync(app.page_picker, app.doc.as_ref());
        app.sync(parent);
        assert_eq!(page_picker::selection(app.page_picker), Some(0));
        assert!(GetDlgItem(parent, i32::from(PREVIOUS)).is_err());
        assert!(GetDlgItem(parent, i32::from(NEXT)).is_err());
        let area = app.viewport();
        assert_eq!(area.left, 0.0);
        assert_eq!(area.right, (app.width as i32 - app.scrollbar_width) as f32);
        app.zoom_to(parent, Zoom::Percent(200))?;
        let command = |id| WPARAM(id as usize);
        process_message(&mut app, parent, WM_COMMAND, command(NEXT), LPARAM(0))?;
        assert_eq!(app.doc.as_ref().unwrap().index, 1);
        assert_eq!(app.zoom, Zoom::Percent(200));
        process_message(&mut app, parent, WM_COMMAND, command(PREVIOUS), LPARAM(0))?;
        assert_eq!(app.doc.as_ref().unwrap().index, 0);
        assert_eq!(app.zoom, Zoom::Percent(200));
        MoveWindow(parent, 0, 0, 1100, 680, false)?;
        app.resize(parent)?;
        app.zoom_to(parent, Zoom::Width)?;
        let area = app.viewport();
        let expected = area.right - area.left - 2.0 * PAGE_MARGIN;
        assert!((app.pages[0].size.0 - expected).abs() <= 1.0);
        app.zoom_to(parent, Zoom::Window)?;
        let wheel = |delta: i16| WPARAM((delta as u16 as usize) << 16);
        process_message(&mut app, parent, WM_MOUSEWHEEL, wheel(-120), LPARAM(0))?;
        assert!(app.scroll_y > 0.0);
        let mut bar_info = app.scrollbar_info();
        GetScrollInfo(app.scrollbar, SB_CTL, &mut bar_info)?;
        assert_eq!(bar_info.nPos, app.scrollbar_info().nPos);
        assert!(bar_info.nPos > 0);
        scrollbar::verify_skin(app.scrollbar_skin, app.scrollbar)?;
        assert_eq!(app.visible_pages(), 0..2);
        let first = app.page_bounds(0);
        let second = app.page_bounds(1);
        assert_eq!(second.top - first.bottom, (PAGE_GAP * app.dpi).round());
        assert!(second.right - second.left > first.right - first.left);
        assert_eq!(page_picker::selection(app.page_picker), Some(0));
        let x = (second.left + second.right) as i32 / 2;
        assert_eq!(
            app.page_at((x as f32, (first.bottom + second.top) / 2.0)),
            None
        );
        let click = LPARAM(x as isize | ((second.top as isize + 4) << 16));
        process_message(&mut app, parent, WM_LBUTTONDOWN, WPARAM(0), click)?;
        process_message(&mut app, parent, WM_LBUTTONUP, WPARAM(0), click)?;
        assert_eq!(app.doc.as_ref().unwrap().index, 1);
        assert_eq!(page_picker::selection(app.page_picker), Some(1));
        assert_eq!(app.page_rect, second);
        let scrollbar = LPARAM(app.scrollbar.0 as isize);
        process_message(
            &mut app,
            parent,
            WM_VSCROLL,
            WPARAM(SB_BOTTOM.0 as usize),
            scrollbar,
        )?;
        assert_eq!(app.scroll_y, app.max_scroll());
        assert_eq!(app.doc.as_ref().unwrap().index, 1);
        GetScrollInfo(app.scrollbar, SB_CTL, &mut bar_info)?;
        assert_eq!(bar_info.nPos, bar_info.nMax - bar_info.nPage as i32 + 1);
        assert_scroll_at_edge(&mut app, parent, wheel(-120), SB_LINEDOWN)?;
        process_message(
            &mut app,
            parent,
            WM_VSCROLL,
            WPARAM(SB_TOP.0 as usize),
            scrollbar,
        )?;
        assert_eq!(app.scroll_y, 0.0);
        assert_eq!(app.doc.as_ref().unwrap().index, 0);
        assert_eq!(page_picker::selection(app.page_picker), Some(0));
        assert_scroll_at_edge(&mut app, parent, wheel(120), SB_LINEUP)?;
        assert_eq!(
            SendMessageW(app.page_picker, CB_GETCOUNT, WPARAM(0), LPARAM(0)).0,
            2
        );
        SendMessageW(app.page_picker, CB_SETCURSEL, WPARAM(1), LPARAM(0));
        assert!(process_message(
            &mut app,
            parent,
            WM_COMMAND,
            WPARAM((CBN_SELENDOK as usize) << 16 | PAGE_PICKER as usize),
            LPARAM(0),
        )?);
        assert_eq!(app.doc.as_ref().unwrap().index, 1);
        APP.with(|state| *state.borrow_mut() = Some(app));
        let files: Vec<u16> = "catatan.txt\0"
            .encode_utf16()
            .chain(source.as_os_str().encode_wide())
            .chain([0, 0])
            .collect();
        let header_size = size_of::<DROPFILES>();
        let drop = GlobalAlloc(GMEM_FIXED, header_size + size_of::<u16>() * files.len())?;
        drop.0.cast::<DROPFILES>().write(DROPFILES {
            pFiles: header_size as u32,
            fWide: true.into(),
            ..Default::default()
        });
        ptr::copy_nonoverlapping(
            files.as_ptr(),
            drop.0.cast::<u8>().add(header_size).cast(),
            files.len(),
        );
        window_proc(parent, WM_DROPFILES, WPARAM(drop.0 as usize), LPARAM(0));
        let source = std::path::absolute(source)?;
        let other = source.with_file_name("Laporan & résumé.pdf");
        APP.with(|state| -> Result<()> {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            assert_eq!(app.doc.as_ref().unwrap().index, 0);
            assert_eq!(page_picker::selection(app.page_picker), Some(0));
            assert_eq!(app.recent.paths(), [source.clone()]);
            app.recent.remember(&other)?;
            let menu = GetSubMenu(GetSubMenu(app.menu, 0), FILE_RECENT_POSITION);
            populate_recent_menu(menu, app.recent.paths(), app.language)?;
            assert_eq!(GetMenuItemCount(menu), 2);
            let mut label = [0; 128];
            let count = GetMenuStringW(
                menu,
                FIRST_RECENT_PDF as u32,
                Some(&mut label),
                MF_BYCOMMAND,
            ) as usize;
            assert!(String::from_utf16_lossy(&label[..count]).starts_with("Laporan && résumé.pdf"));
            assert_eq!(
                RecentPdfs::load(Some(recent_file.clone())).paths(),
                [other.clone(), source.clone()]
            );
            process_message(
                app,
                parent,
                WM_COMMAND,
                command(FIRST_RECENT_PDF + 1),
                LPARAM(0),
            )?;
            assert_eq!(app.doc.as_ref().unwrap().source, source);
            assert_eq!(app.recent.paths(), [source.clone(), other.clone()]);
            assert_eq!(
                RecentPdfs::load(Some(recent_file.clone())).paths(),
                [source.clone(), other.clone()]
            );
            Ok(())
        })?;

        let mut indonesian_sign_width = 0;
        for (language, zoom, expected) in [
            (Language::Indonesian, Zoom::Window, "Pas jendela  ▾"),
            (Language::Indonesian, Zoom::Percent(120), "120%  ▾"),
            (Language::English, Zoom::Percent(75), "75%  ▾"),
            (Language::English, Zoom::Window, "Fit window  ▾"),
            (Language::English, Zoom::Width, "Fit width  ▾"),
            (Language::Indonesian, Zoom::Width, "Pas lebar  ▾"),
            (Language::Indonesian, Zoom::Window, "Pas jendela  ▾"),
        ] {
            APP.with(|state| {
                let mut state = state.borrow_mut();
                let app = state.as_mut().unwrap();
                if app.language != language {
                    app.set_language(language).unwrap();
                    app.resize(parent).unwrap();
                }
                let tool_rect = |id| {
                    let (_, tool) = app
                        .toolbar
                        .iter()
                        .find(|(tool_id, _)| *tool_id == id)
                        .unwrap();
                    let mut rect = RECT::default();
                    GetWindowRect(*tool, &mut rect).unwrap();
                    rect
                };
                let sign = tool_rect(SIGN);
                let sketch = tool_rect(SKETCH);
                let shape = tool_rect(SHAPE);
                let gap = (3.0 * app.dpi).round() as i32;
                assert_eq!(sign.top, shape.top);
                assert_eq!(sign.left - sketch.right, gap);
                assert_eq!(shape.left - sign.right, gap);
                if language == Language::Indonesian {
                    indonesian_sign_width = sign.right - sign.left;
                } else {
                    assert!(sign.right - sign.left < indonesian_sign_width);
                }
                app.zoom_to(parent, zoom).unwrap();
                app.sync(parent);
                let tools = GetSubMenu(app.menu, 2);
                let mut label = [0; 64];
                let len =
                    GetMenuStringW(tools, ERASE as u32, Some(&mut label), MF_BYCOMMAND) as usize;
                assert_eq!(
                    String::from_utf16_lossy(&label[..len]),
                    language.text(("&Hapus objek", "&Erase object"))
                );
                let languages = GetSubMenu(app.menu, 3);
                let selected = if language == Language::English {
                    ENGLISH
                } else {
                    INDONESIAN
                };
                assert_ne!(
                    GetMenuState(languages, selected as u32, MF_BYCOMMAND) & MF_CHECKED.0,
                    0
                );
            });
            let mut event = MSG::default();
            assert!(
                PeekMessageW(
                    &mut event,
                    parent,
                    WM_SYNC_ZOOM_LABEL,
                    WM_SYNC_ZOOM_LABEL,
                    PM_REMOVE
                )
                .as_bool()
            );
            window_proc(parent, event.message, event.wParam, event.lParam);
            let mut label = [0; 64];
            let count = GetWindowTextW(button, &mut label) as usize;
            assert_eq!(String::from_utf16_lossy(&label[..count]), expected);
        }
        APP.with(|state| -> Result<()> {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            let click_at = |app: &App, point: Point| {
                let (pos, _) = app.form_rect((point, point));
                LPARAM(pos.x as isize | ((pos.y as isize) << 16))
            };
            let press = |app: &mut App, click| {
                process_message(app, parent, WM_LBUTTONDOWN, WPARAM(0), click)
            };
            let release =
                |app: &mut App, click| process_message(app, parent, WM_LBUTTONUP, WPARAM(0), click);
            app.open(parent, links.to_owned())?;
            app.zoom_to(parent, Zoom::Percent(100))?;

            let named = click_at(app, (156.0 / 595.0, 70.0 / 842.0));
            let outside = click_at(app, (0.6, 0.2));
            assert!(app.over_pdf_link(mouse_point(named)));
            assert!(!app.over_pdf_link(mouse_point(outside)));
            app.tool = HIGHLIGHT;
            assert!(!app.over_pdf_link(mouse_point(named)));
            app.tool = READ;
            press(app, named)?;
            assert!(!app.over_pdf_link(mouse_point(named)));
            process_message(app, parent, WM_MOUSEMOVE, WPARAM(0), outside)?;
            release(app, named)?;
            assert_eq!(app.doc.as_ref().unwrap().index, 0);
            assert_eq!(app.scroll_y, 0.0);

            let local = click_at(app, (156.0 / 595.0, 110.0 / 842.0));
            press(app, local)?;
            release(app, local)?;
            assert_eq!(app.doc.as_ref().unwrap().index, 0);
            assert!((app.scroll_y - 372.0 * f64::from(app.actual_scale())).abs() < 2.0);

            app.jump_to_page(0, 0.0);
            app.update_view(parent)?;
            press(app, named)?;
            release(app, named)?;
            assert_eq!(page_picker::selection(app.page_picker), Some(1));
            let offset = app.scroll_y - app.pages[1].top + f64::from(PAGE_MARGIN);
            assert!((offset - 342.0 * f64::from(app.actual_scale())).abs() < 2.0);
            assert_eq!(app.zoom, Zoom::Percent(100));
            assert!(!app.doc.as_ref().unwrap().dirty());

            app.go_to_page(parent, 0)?;
            assert!(app.over_pdf_link(mouse_point(named)));
            app.doc
                .as_mut()
                .unwrap()
                .add(Mark::Highlight((0.20, 0.07), (0.30, 0.10)))?;
            assert!(!app.over_pdf_link(mouse_point(named)));
            app.doc.as_mut().unwrap().undo()?;
            assert!(app.over_pdf_link(mouse_point(named)));
            Ok(())
        })?;
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        APP.with(|state| {
            let mut state = state.borrow_mut();
            let app = state.as_mut().unwrap();
            app.contrast = false;
            for (dark, expected) in [
                (true, chrome::DARK_SURFACE),
                (false, chrome::LIGHT_SURFACE),
                (true, chrome::DARK_SURFACE),
            ] {
                app.dark = dark;
                app.apply_theme(parent);
                let result = window_proc(
                    parent,
                    WM_CTLCOLORSTATIC,
                    WPARAM(dc.0 as usize),
                    LPARAM(button.0 as isize),
                );
                let mut brush = LOGBRUSH::default();
                assert_ne!(
                    GetObjectW(
                        HBRUSH(result.0 as *mut _),
                        std::mem::size_of::<LOGBRUSH>() as i32,
                        Some((&mut brush as *mut LOGBRUSH).cast())
                    ),
                    0
                );
                assert_eq!(brush.lbColor, chrome::colorref(expected));
            }
            assert_eq!(
                GetMenuItemCount(GetSubMenu(app.menu, 0)),
                FILE_COMMANDS.len() as i32 + 1
            );
            assert_eq!(
                GetMenuItemCount(GetSubMenu(app.menu, 1)),
                VIEW_COMMANDS.len() as i32
            );
            assert_eq!(
                GetMenuItemCount(GetSubMenu(app.menu, 2)),
                TOOLS.len() as i32
            );
            DestroyMenu(app.menu).unwrap();
            let _ = DeleteObject(app.font);
            let _ = DeleteObject(app.action_font);
            let _ = DeleteObject(app.icon_font);
        });
        let _ = DeleteDC(dc);
        PAINT_COLORS.with(|colors| colors.take().delete());
        APP.with(|state| state.borrow_mut().take());
        DestroyWindow(parent)?;
    }
    Ok(())
}
