//! The System page: a strip of module chips over three columns, as the
//! reference lays it out (`system.rs:39-49`, `Cols` `:168-190`):
//!
//! ```text
//! [chips 40, gap 6, 10 below]
//! dash 182        | mid (rest)            | top 172
//! gauges 86       | USAGE HISTORY + chart | TOP PROCESSES
//! DETAILS rows    | sub chart 56          |
//! ```
//!
//! Everything here is the reference's own geometry and type scale; only the
//! data behind it is Linux's (`/proc`, `/sys`), and a reading the machine
//! cannot give says so instead of showing a made-up number.

use notch_core::data::{battery, cpu, diskio, disks, gpu, mem, net, procs};
use notch_core::geom::{palette, Color, Point, Rect};
use notch_core::text;

use crate::canvas::{Align, Canvas, TextStyle, Weight};
use crate::icons::{self, Icon};
use crate::pages::content_rect;

pub mod chart;
pub mod history;
pub use history::History;

use chart::{
    bar_chart, chart_box, labelled_bars, mirrored, nice_ceiling, peak, plot, stacked_meter, Fill,
};

/// The module strip, and the gap under it (`system.rs:41-42`).
const STRIP_H: f32 = 40.0;
const STRIP_GAP: f32 = 10.0;
/// Gap between chips (`system.rs:40`).
const CHIP_GAP: f32 = 6.0;

/// The three columns (`system.rs:50-55`).
const FULL_W: f32 = 584.0;
const DASH_W: f32 = 182.0;
const TOP_W: f32 = 172.0;
const COL_GAP: f32 = 16.0;

/// Stats' dashboard proportions (`system.rs:60-64`).
const DASH_H: f32 = 86.0;
const RING: f32 = 70.0;
const GAUGE: f32 = 50.0;
const RING_W: f32 = 7.0;
const GAUGE_W: f32 = 5.0;

/// Section titles, detail rows, the sub chart and process rows (`system.rs:65-70`).
const SEP_H: f32 = 20.0;
const DETAIL_H: f32 = 20.0;
const SUB_H: f32 = 56.0;
const DRIVE_H: f32 = 37.0;
const PROC_H: f32 = 22.0;

const PLACEHOLDER: &str = "—";

/// Accents copied from the reference (`system.rs:83-98`).
const SYSTEM_C: Color = palette::RED;
const USER_C: Color = palette::BLUE;
const REST_C: Color = Color::rgba(255, 255, 255, 67);
const CORE_C: Color = palette::BLUE;
const IN_C: Color = palette::BLUE;
const OUT_C: Color = palette::RED;
const APP_C: Color = palette::BLUE;
const CACHED_C: Color = Color::rgba(255, 255, 255, 107);
const FREE_C: Color = Color::rgba(255, 255, 255, 67);
const CORE_W_C: Color = palette::ORANGE;
const ACCENT: Color = palette::ACCENT;

/// Every reading the page can show, as of the last sample.
#[derive(Clone, Debug, Default)]
pub struct Data {
    pub cpu: Option<cpu::Usage>,
    pub mem: Option<mem::Reading>,
    pub drives: Vec<disks::Drive>,
    pub net: Option<net::Counters>,
    pub net_rate: Option<net::Rate>,
    pub net_info: Option<net::Info>,
    pub pressure: Option<notch_core::data::pressure::Pressure>,
    pub fans: Vec<notch_core::data::fans::Fan>,
    pub fan_state: Option<notch_core::data::fan::FanState>,
    pub disk_rate: Option<diskio::Rate>,
    pub battery: Option<battery::Battery>,
    pub gpu: Option<gpu::Gpu>,
    pub power_w: Option<f32>,
    pub cpu_temp_c: Option<f32>,
    pub cpu_mhz: Option<u32>,
    pub cpu_base_mhz: Option<u32>,
    pub uptime_s: Option<u64>,
    pub top_cpu: Vec<procs::Process>,
    pub top_mem: Vec<procs::Process>,
    pub top_io: Vec<procs::Process>,
    /// The counters were asked for; an empty list then means "no I/O".
    pub io_sampled: bool,
    /// The last minute of each module, recorded by the sampler.
    pub history: History,
}

impl Data {
    /// Whether the first full reading has arrived. The page waits for the
    /// CPU, as the reference waits for its first reading (`system.rs:151-155`);
    /// showing Memory in the meantime made the card change page as it opened.
    pub fn is_empty(&self) -> bool {
        self.cpu.is_none()
    }
}

/// The modules, in the reference's order (`sysmon.rs:18-27`). Games has no
/// counterpart on Linux and is not offered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Module {
    #[default]
    Cpu,
    Gpu,
    Memory,
    Drives,
    Network,
    Power,
    Fan,
}

impl Module {
    pub const ALL: [Module; 7] = [
        Module::Cpu,
        Module::Gpu,
        Module::Memory,
        Module::Drives,
        Module::Network,
        Module::Power,
        Module::Fan,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Module::Cpu => "CPU",
            Module::Gpu => "GPU",
            Module::Memory => "Memory",
            Module::Drives => "Drives",
            Module::Network => "Network",
            Module::Power => "Power",
            Module::Fan => "Fan",
        }
    }

    /// Where this module's row lives in the history ring; matches `ALL`.
    pub fn index(self) -> usize {
        match self {
            Module::Cpu => 0,
            Module::Gpu => 1,
            Module::Memory => 2,
            Module::Drives => 3,
            Module::Network => 4,
            Module::Power => 5,
            Module::Fan => 6,
        }
    }

    /// The widest value the chip can show, so its width never changes with
    /// the value (`system.rs:209-219`).
    pub fn widest_value(self) -> &'static str {
        match self {
            Module::Drives | Module::Network => "999 MB/s",
            Module::Power => "1888 W",
            Module::Fan => "9999 RPM",
            _ => "100%",
        }
    }

    /// The chart's top: a fixed ceiling for the shares and the watts, the
    /// minute's own peak for a rate nobody can bound.
    pub fn chart_top(self, peak: f32) -> f32 {
        match self {
            Module::Network | Module::Drives => peak.max(1024.0),
            // The same ceiling the power ring uses.
            Module::Power => 60.0,
            _ => 1.0,
        }
    }

    /// Whether this machine reports the module at all.
    pub fn available(self, data: &Data) -> bool {
        match self {
            Module::Cpu => data.cpu.is_some(),
            Module::Gpu => data.gpu.is_some(),
            Module::Memory => data.mem.is_some(),
            Module::Drives => !data.drives.is_empty(),
            Module::Network => data.net.is_some(),
            // Power now carries the battery too: one page for the plug, the
            // cell and the draw.
            Module::Power => data.power_w.is_some() || data.battery.is_some(),
            Module::Fan => {
                !data.fans.is_empty() || data.fan_state.as_ref().is_some_and(|s| s.available)
            }
        }
    }
}

/// Draw the header, the strip and the selected module's columns.
pub fn draw(c: &mut impl Canvas, body: Rect, data: &Data, selected: Module, alpha: f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return;
    }
    c.with_alpha(alpha, |c| draw_page(c, body, data, selected));
}

fn draw_page(c: &mut impl Canvas, body: Rect, data: &Data, selected: Module) {
    let content = content_rect(body);
    if data.is_empty() {
        c.text(
            "Reading…",
            Rect::new(content.x, content.y, content.w, 24.0),
            &TextStyle::body().color(palette::TEXT_DIM),
        );
        return;
    }

    let modules = offered(data);
    if modules.is_empty() {
        return;
    }
    // A module that stops being reported (a battery removed) falls back to
    // the CPU, as the reference does (`system.rs:145`).
    let selected = if modules.contains(&selected) {
        selected
    } else {
        Module::Cpu
    };

    let strip = Rect::new(content.x, content.y, content.w, STRIP_H);
    draw_strip(c, strip, &modules, data, selected);

    let panel = Rect::new(
        content.x,
        content.y + STRIP_H + STRIP_GAP,
        content.w,
        (content.h - STRIP_H - STRIP_GAP).max(0.0),
    );
    let cols = Cols::new(panel);
    match selected {
        Module::Cpu => cpu_page(c, data, &cols),
        Module::Gpu => gpu_page(c, data, &cols),
        Module::Memory => memory_page(c, data, &cols),
        Module::Drives => drives_page(c, data, &cols),
        Module::Network => network_page(c, data, &cols),
        Module::Power => power_page(c, data, &cols),
        Module::Fan => fan_page(c, data, &cols),
    }
}

/// The modules this machine reports, in display order.
fn offered(data: &Data) -> Vec<Module> {
    Module::ALL
        .into_iter()
        .filter(|m| m.available(data))
        .collect()
}

/// The chip under a point of the open card's body, if any.
pub fn chip_at(body: Rect, data: &Data, at: Point) -> Option<Module> {
    let content = content_rect(body);
    let strip = Rect::new(content.x, content.y, content.w, STRIP_H);
    let modules = offered(data);
    let n = modules.len();
    modules
        .into_iter()
        .zip(chip_rects(strip, n))
        .find(|(_, rect)| rect.contains(at))
        .map(|(module, _)| module)
}

/// Chip rectangles across the strip: equal widths, fixed gaps
/// (`system.rs:221-235`; six chips fit evenly at the default width).
pub fn chip_rects(strip: Rect, n: usize) -> Vec<Rect> {
    if n == 0 {
        return Vec::new();
    }
    let gap = CHIP_GAP;
    let w = (strip.w - gap * (n as f32 - 1.0)) / n as f32;
    (0..n)
        .map(|i| {
            let x = strip.x + i as f32 * (w + gap);
            Rect::new(x, strip.y, w, strip.h)
        })
        .collect()
}

// ------------------------------------------------------------------ columns

/// The three columns under the strip (`system.rs:168-190`).
struct Cols {
    dash: Rect,
    mid: Rect,
    top: Rect,
}

impl Cols {
    fn new(r: Rect) -> Self {
        let k = (r.w / FULL_W).min(1.0);
        let dash = Rect::new(r.x, r.y, DASH_W * k, r.h);
        let top = Rect::new(r.right() - TOP_W * k, r.y, TOP_W * k, r.h);
        let mid = Rect::new(
            dash.right() + COL_GAP,
            r.y,
            (top.x - dash.right() - 2.0 * COL_GAP).max(0.0),
            r.h,
        );
        Cols { dash, mid, top }
    }
}

// ------------------------------------------------------------------ strip

/// What a chip draws behind its value.
enum Spark {
    /// The module's own minute.
    Minute,
    /// A level (the battery's charge), as a bar.
    Level(f32, Color),
}

fn draw_strip(c: &mut impl Canvas, strip: Rect, modules: &[Module], data: &Data, selected: Module) {
    for (module, rect) in modules.iter().zip(chip_rects(strip, modules.len())) {
        let on = *module == selected;
        let ground = if on {
            Color::rgba(255, 255, 255, 38)
        } else {
            palette::SURFACE
        };
        c.fill_rrect(rect, 10.0, ground);

        let (value, spark) = chip_value(data, *module);
        // The minute behind the value, faint under the text (`system.rs:245-266`).
        let band = Rect::new(
            rect.x + 6.0,
            rect.y + rect.h * 0.45,
            rect.w - 12.0,
            rect.h * 0.55 - 4.0,
        );
        match spark {
            Some(Spark::Minute) => {
                let values: Vec<f32> = data.history.values(*module).collect();
                let top = module.chart_top(peak(&values));
                let color = ACCENT.with_alpha(if on { 230 } else { 140 });
                plot(c, &values, top, color, band, Fill::Faint);
            }
            Some(Spark::Level(f, color)) => {
                let bar = Rect::new(rect.x + 10.0, rect.bottom() - 9.0, rect.w - 20.0, 3.0);
                c.fill_rrect(bar, 1.5, palette::TRACK);
                c.fill_rrect(
                    Rect::new(bar.x, bar.y, (bar.w * f.clamp(0.0, 1.0)).max(bar.h), bar.h),
                    1.5,
                    color,
                );
            }
            None => {}
        }

        let ink = if on { palette::TEXT } else { palette::TEXT_DIM };
        c.text(
            module.title(),
            Rect::new(rect.x + 10.0, rect.y + 4.0, rect.w - 20.0, 14.0),
            &TextStyle::caption().weight(Weight::Semibold).color(ink),
        );
        c.text(
            &value,
            Rect::new(rect.x + 10.0, rect.y + 17.0, rect.w - 20.0, 18.0),
            &TextStyle::body()
                .weight(Weight::Semibold)
                .tabular(true)
                .color(palette::TEXT),
        );
    }
}

/// The value a chip leads with, and the minute behind it (`system.rs:270-310`).
fn chip_value(data: &Data, module: Module) -> (String, Option<Spark>) {
    let value = match module {
        Module::Cpu => data
            .cpu
            .as_ref()
            .map(|c| (text::pct(c.load), Some(Spark::Minute))),
        Module::Gpu => data
            .gpu
            .as_ref()
            .map(|g| (text::pct(g.util), Some(Spark::Minute))),
        Module::Memory => data
            .mem
            .as_ref()
            .map(|m| (text::pct(m.used_fraction()), Some(Spark::Minute))),
        Module::Drives => data
            .disk_rate
            .map(|r| (text::rate(r.read_bps + r.write_bps), Some(Spark::Minute))),
        Module::Network => data
            .net_rate
            .map(|r| (text::rate(r.rx_bps), Some(Spark::Minute))),
        Module::Power => match &data.battery {
            Some(b) => Some((
                format!("{}%", b.capacity.min(100.0) as u32),
                Some(Spark::Level(b.capacity / 100.0, battery_color(b))),
            )),
            None => data.power_w.map(|w| (text::watts(w), Some(Spark::Minute))),
        },
        Module::Fan => data.fans.first().map(|fan| {
            (
                format!("{} RPM", fan.rpm),
                Some(Spark::Level(fan.rpm as f32 / 6000.0, CORE_C)),
            )
        }),
    };
    value.unwrap_or_else(|| (PLACEHOLDER.into(), None))
}

// ------------------------------------------------------------------ dashboard

/// One of the smaller gauges beside the centre ring (`system.rs:977-1004`).
struct Gauge {
    frac: Option<f32>,
    value: String,
    label: &'static str,
    color: Color,
}

impl Gauge {
    fn unknown(label: &'static str) -> Gauge {
        Gauge {
            frac: None,
            value: PLACEHOLDER.into(),
            label,
            color: palette::TRACK,
        }
    }
}

fn temperature(t: f32) -> Gauge {
    Gauge {
        frac: Some((t - 20.0) / 80.0),
        value: format!("{t:.0}°C"),
        label: "Temperature",
        color: heat_color(t),
    }
}

/// Stats' pie chart: parts in turn from twelve o'clock, the value inside.
struct Ring {
    parts: Vec<(f32, Color)>,
    value: String,
}

fn dashboard_sizes(r: Rect) -> (f32, f32) {
    let d = RING.min(r.h - 10.0).min(r.w * 0.4);
    (d, (GAUGE * d / RING).min((r.w - d) / 2.0 - 6.0))
}

fn dashboard(c: &mut impl Canvas, r: Rect, left: &Gauge, ring: &Ring, right: &Gauge) {
    let (d, g) = dashboard_sizes(r);
    let center = r.center();
    draw_ring(c, center, d, ring);
    let gy = center.y - 6.0;
    draw_gauge(c, Point::new(r.x + g / 2.0 + 2.0, gy), g, left);
    draw_gauge(c, Point::new(r.right() - g / 2.0 - 2.0, gy), g, right);
}

fn draw_ring(c: &mut impl Canvas, center: Point, d: f32, ring: &Ring) {
    let radius = d / 2.0 - RING_W / 2.0;
    c.stroke_circle(center, radius, palette::TRACK, RING_W);
    let mut start = 0.0f32;
    for &(f, color) in &ring.parts {
        let f = f.clamp(0.0, (1.0 - start).max(0.0));
        if f > 0.002 {
            c.arc(center, radius, start, f, color, RING_W);
        }
        start += f;
    }
    let size = (d * 0.21).clamp(11.0, 15.0);
    c.text(
        &ring.value,
        Rect::from_center(center, d - 2.0 * RING_W - 2.0, size + 6.0),
        &TextStyle::new(size)
            .weight(Weight::Semibold)
            .tabular(true)
            .align(Align::Center)
            .color(palette::TEXT),
    );
}

fn draw_gauge(c: &mut impl Canvas, center: Point, d: f32, g: &Gauge) {
    if d < 20.0 {
        return;
    }
    let radius = d / 2.0 - GAUGE_W / 2.0;
    c.stroke_circle(center, radius, palette::TRACK, GAUGE_W);
    if let Some(f) = g.frac.filter(|f| f.is_finite()) {
        c.arc(center, radius, 0.0, f.clamp(0.0, 1.0), g.color, GAUGE_W);
    }
    let inner = d - 2.0 * GAUGE_W - 2.0;
    let size = if g.value.chars().count() > 4 {
        10.0
    } else {
        11.0
    };
    c.text(
        &g.value,
        Rect::from_center(center, inner, 16.0),
        &TextStyle::new(size)
            .weight(Weight::Semibold)
            .tabular(true)
            .align(Align::Center)
            .color(palette::TEXT),
    );
    c.text(
        g.label,
        Rect::new(
            center.x - d / 2.0 - 14.0,
            center.y + d / 2.0 + 1.0,
            d + 28.0,
            13.0,
        ),
        &TextStyle::new(10.0)
            .color(palette::TEXT_DIM)
            .align(Align::Center),
    );
}

// ------------------------------------------------------------------ details

/// One line of details: an optional dot naming a part's colour, the label
/// and the value at the right (`Row::draw`, `system.rs:1087-1113`).
struct Row {
    dot: Option<Color>,
    label: &'static str,
    value: String,
}

impl Row {
    fn dot(c: Color, label: &'static str, value: String) -> Row {
        Row {
            dot: Some(c),
            label,
            value,
        }
    }

    fn plain(label: &'static str, value: String) -> Row {
        Row {
            dot: None,
            label,
            value,
        }
    }

    fn draw(&self, c: &mut impl Canvas, r: Rect) {
        let mut x = r.x;
        if let Some(color) = self.dot {
            c.fill_rrect(Rect::new(r.x, r.center().y - 4.0, 8.0, 8.0), 2.0, color);
            x += 14.0;
        }
        let value_style = TextStyle::footnote()
            .tabular(true)
            .align(Align::Right)
            .color(palette::TEXT);
        let value_w = c
            .measure(&self.value, &value_style, r.w)
            .0
            .min((r.right() - x) * 0.66);
        c.text(
            &self.value,
            Rect::new(r.right() - value_w - 2.0, r.y, value_w + 2.0, r.h),
            &value_style,
        );
        c.text(
            self.label,
            Rect::new(x, r.y, (r.right() - value_w - 8.0 - x).max(0.0), r.h),
            &TextStyle::footnote().color(palette::TEXT_DIM),
        );
    }
}

fn details(c: &mut impl Canvas, r: Rect, title: &str, rows: &[Row]) {
    let (head, rest) = r.split_top(SEP_H);
    separator(c, head, title);
    for (row, rect) in rows.iter().zip(stack(rest, DETAIL_H)) {
        row.draw(c, rect);
    }
}

/// Rows of height `h` down `r`, as many as fit (`system.rs:1120-1127`).
fn stack(r: Rect, h: f32) -> Vec<Rect> {
    let n = ((r.h + 0.5) / h).floor().max(0.0) as usize;
    (0..n)
        .map(|i| Rect::new(r.x, r.y + i as f32 * h, r.w, h))
        .collect()
}

/// Stats' section title: small capitals between two hairlines
/// (`system.rs:1130-1142`).
fn separator(c: &mut impl Canvas, r: Rect, title: &str) {
    let style = TextStyle::new(10.0)
        .weight(Weight::Semibold)
        .color(palette::TEXT_FAINT)
        .align(Align::Center);
    let text_w = c.measure(title, &style, r.w).0;
    let cy = r.center().y.round();
    let line_w = ((r.w - text_w) / 2.0 - 8.0).max(0.0);
    if line_w >= 6.0 {
        c.fill_rect(Rect::new(r.x, cy, line_w, 1.0), chart::RULE_C);
        c.fill_rect(
            Rect::new(r.right() - line_w, cy, line_w, 1.0),
            chart::RULE_C,
        );
    }
    c.text(title, r, &style);
}

/// The middle column: a titled usage chart, and a titled second chart under
/// it (`history_column`, `system.rs:1144-1152`).
fn history_column(c: &mut impl Canvas, r: Rect, title: &str, sub_title: &str) -> (Rect, Rect) {
    let (head, rest) = r.split_top(SEP_H);
    separator(c, head, title);
    let (chart, rest) = rest.split_top((rest.h - SEP_H - SUB_H - 4.0).max(0.0));
    let (sub_head, sub) = rest.split_top(SEP_H + 4.0);
    separator(c, sub_head.offset(0.0, 2.0), sub_title);
    (chart, Rect::new(sub.x, sub.y, sub.w, SUB_H.min(sub.h)))
}

fn minute(data: &Data, module: Module) -> Vec<f32> {
    data.history.values(module).collect()
}

// ------------------------------------------------------------------ CPU

fn cpu_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let Some(cpu) = &data.cpu else { return };
    let left = match (data.cpu_temp_c, data.power_w) {
        (Some(t), _) => temperature(t),
        (None, Some(w)) => Gauge {
            frac: Some(w / 125.0),
            value: text::watts(w),
            label: "Power",
            color: palette::ORANGE,
        },
        _ => Gauge::unknown("Temperature"),
    };
    let right = match data.cpu_mhz {
        Some(mhz) => Gauge {
            frac: data
                .cpu_base_mhz
                .map(|base| mhz as f32 / (base as f32 * 1.5)),
            value: text::speed(mhz),
            label: "GHz",
            color: CORE_C,
        },
        None => Gauge::unknown("GHz"),
    };
    let ring = Ring {
        parts: vec![(cpu.system, SYSTEM_C), (cpu.user, USER_C)],
        value: text::pct(cpu.load),
    };
    let (dash, rest) = cols.dash.split_top(DASH_H);
    dashboard(c, dash, &left, &ring, &right);

    let rows = vec![
        Row::dot(SYSTEM_C, "System", text::pct(cpu.system)),
        Row::dot(USER_C, "User", text::pct(cpu.user)),
        Row::dot(REST_C, "Idle", text::pct(1.0 - cpu.load)),
        Row::plain("Threads", cpu.cores.len().to_string()),
        Row::plain(
            "Uptime",
            data.uptime_s
                .map(text::uptime)
                .unwrap_or_else(|| PLACEHOLDER.into()),
        ),
    ];
    details(c, rest, "DETAILS", &rows);

    let (chart, sub) = history_column(c, cols.mid, "USAGE HISTORY", "PER CORE");
    chart_box(c, chart);
    plot(
        c,
        &minute(data, Module::Cpu),
        1.0,
        ACCENT,
        chart.inset_xy(1.0, 1.0),
        Fill::Gradient,
    );
    let bars: Vec<(f32, Color)> = cpu.cores.iter().map(|l| (*l, CORE_C)).collect();
    if bars.is_empty() {
        c.fill_rrect(sub, chart::BOX_R, chart::BOX_C);
        c.text(
            "Not reported",
            sub,
            &TextStyle::caption()
                .color(palette::TEXT_FAINT)
                .align(Align::Center),
        );
    } else {
        bar_chart(c, sub, &bars);
    }

    processes(c, cols.top, &data.top_cpu, ProcessKind::Cpu, "Reading…");
}

// ------------------------------------------------------------------ GPU

fn gpu_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let Some(gpu) = &data.gpu else { return };
    let left = match gpu.temp_c {
        Some(t) => temperature(t),
        None => Gauge::unknown("Temperature"),
    };
    let right = match gpu.mem_total {
        0 => Gauge::unknown("Memory"),
        _ => Gauge {
            frac: Some(gpu.mem_fraction()),
            value: text::bytes(gpu.mem_used),
            label: "Memory",
            color: palette::PURPLE,
        },
    };
    let ring = Ring {
        parts: vec![(gpu.util, ACCENT)],
        value: text::pct(gpu.util),
    };
    let (dash, rest) = cols.dash.split_top(DASH_H);
    dashboard(c, dash, &left, &ring, &right);

    // NVML reports no per-engine load; the four dashed rows were noise.
    let rows = vec![Row::plain(
        "Memory",
        format!(
            "{} / {}",
            text::bytes(gpu.mem_used),
            text::bytes(gpu.mem_total)
        ),
    )];
    details(c, rest, "DETAILS", &rows);

    let (chart, sub) = history_column(c, cols.mid, "USAGE HISTORY", "ENGINES");
    chart_box(c, chart);
    plot(
        c,
        &minute(data, Module::Gpu),
        1.0,
        ACCENT,
        chart.inset_xy(1.0, 1.0),
        Fill::Gradient,
    );
    c.fill_rrect(sub, chart::BOX_R, chart::BOX_C);
    c.text(
        "Engines not reported",
        sub,
        &TextStyle::caption()
            .color(palette::TEXT_FAINT)
            .align(Align::Center),
    );

    let (head, rest) = cols.top.split_top(SEP_H);
    separator(c, head, "ADAPTER");
    let (name_rect, rest) = rest.split_top(36.0);
    c.text(
        &gpu.name,
        name_rect.inset_xy(0.0, 2.0),
        &TextStyle::footnote()
            .weight(Weight::Semibold)
            .wrap(true)
            .color(palette::TEXT),
    );
    let mut items = Vec::new();
    if let Some(kind) = &gpu.kind {
        items.push(Row::plain("Type", kind.clone()));
    }
    if let Some(w) = gpu.watts {
        items.push(Row::plain("Power", text::watts(w)));
    }
    if let Some(t) = gpu.temp_c {
        items.push(Row::plain("Temperature", format!("{t:.0}°C")));
    }
    for (row, rect) in items.iter().zip(stack(rest, DETAIL_H)) {
        row.draw(c, rect);
    }
}

// ------------------------------------------------------------------ memory

fn memory_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let Some(mem) = &data.mem else { return };
    let total = mem.total.max(1) as f32;
    let app = mem.app() as f32 / total;
    let cached = mem.cached_total() as f32 / total;
    let free = mem.free as f32 / total;

    let ring = Ring {
        parts: vec![(app, APP_C), (cached, CACHED_C)],
        value: text::pct(mem.used_fraction()),
    };
    let right = if mem.swap_total > 0 {
        Gauge {
            frac: Some(mem.swap_used() as f32 / mem.swap_total as f32),
            value: text::bytes(mem.swap_used() * 1024),
            label: "Swap",
            color: palette::YELLOW,
        }
    } else {
        Gauge {
            frac: Some(0.0),
            value: text::bytes(0),
            label: "Swap",
            color: palette::YELLOW,
        }
    };
    let (dash, rest) = cols.dash.split_top(DASH_H);
    let pressure = match &data.pressure {
        Some(p) => Gauge {
            frac: Some(p.some10),
            // A tenth of a percent is what an idle machine reports; "0%" read
            // as broken, "Low" says the same thing honestly.
            value: if p.some10 < 0.01 {
                "Low".into()
            } else {
                text::pct(p.some10)
            },
            label: "Pressure",
            color: if p.some10 >= 0.7 {
                palette::RED
            } else if p.some10 >= 0.35 {
                palette::ORANGE
            } else {
                ACCENT
            },
        },
        None => Gauge::unknown("Pressure"),
    };
    dashboard(c, dash, &pressure, &ring, &right);

    let rows = vec![
        Row::dot(APP_C, "App", text::bytes(mem.app() * 1024)),
        Row::dot(CACHED_C, "Cached", text::bytes(mem.cached_total() * 1024)),
        Row::dot(FREE_C, "Free", text::bytes(mem.free * 1024)),
        Row::plain("Available", text::bytes(mem.available * 1024)),
        Row::plain("Swap used", text::bytes(mem.swap_used() * 1024)),
    ];
    details(c, rest, "DETAILS", &rows);

    let (chart, sub) = history_column(c, cols.mid, "USAGE HISTORY", "USED");
    chart_box(c, chart);
    plot(
        c,
        &minute(data, Module::Memory),
        1.0,
        ACCENT,
        chart.inset_xy(1.0, 1.0),
        Fill::Gradient,
    );
    stacked_meter(
        c,
        sub,
        &[(app, APP_C), (cached, CACHED_C), (free, FREE_C)],
        &text::bytes(mem.used() * 1024),
        &format!("of {}", text::bytes(mem.total * 1024)),
        "",
    );

    processes(c, cols.top, &data.top_mem, ProcessKind::Memory, "Reading…");
}

// ------------------------------------------------------------------ drives

fn drives_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let (head, rest) = cols.dash.split_top(SEP_H);
    separator(c, head, "DRIVES");
    if data.drives.is_empty() {
        c.text(
            "Reading…",
            rest.split_top(DETAIL_H).0,
            &TextStyle::footnote().color(palette::TEXT_FAINT),
        );
    }
    for (drive, slot) in data.drives.iter().zip(stack(rest, DRIVE_H)) {
        drive_row(c, drive, slot);
    }

    let (head, rest) = cols.mid.split_top(SEP_H);
    separator(c, head, "USAGE HISTORY");
    chart_box(c, rest);
    let read: Vec<f32> = data.history.disk_read().collect();
    let write: Vec<f32> = data.history.disk_write().collect();
    let top = nice_ceiling(peak(&read).max(peak(&write)));
    mirrored(
        c,
        rest,
        &chart::Mirror {
            up: &read,
            up_c: IN_C,
            down: &write,
            down_c: OUT_C,
            label: &text::rate(top as f64),
            faint: palette::TEXT_FAINT,
        },
    );

    let empty = if data.io_sampled {
        "No disk I/O"
    } else {
        "Reading…"
    };
    processes(c, cols.top, &data.top_io, ProcessKind::Io, empty);
}

fn drive_row(c: &mut impl Canvas, drive: &disks::Drive, r: Rect) {
    let line = Rect::new(r.x, r.y + 2.0, r.w, 18.0);
    let free = format!("{} free", text::bytes(drive.available));
    let free_style = TextStyle::footnote()
        .tabular(true)
        .align(Align::Right)
        .color(palette::TEXT_DIM);
    let free_w = c.measure(&free, &free_style, r.w).0;
    c.text(
        &free,
        Rect::new(line.right() - free_w - 2.0, line.y, free_w + 2.0, line.h),
        &free_style,
    );
    let name = format!("{}  {}", drive.mount, drive.label());
    c.text(
        &name,
        Rect::new(line.x, line.y, (line.w - free_w - 8.0).max(0.0), line.h),
        &TextStyle::footnote()
            .weight(Weight::Semibold)
            .color(palette::TEXT),
    );
    let bar = Rect::new(r.x, line.bottom() + 4.0, r.w, 6.0);
    c.fill_rrect(bar, 3.0, palette::TRACK);
    let used = drive.used_fraction();
    let fill = if used >= 0.9 {
        palette::RED
    } else if used >= 0.75 {
        palette::ORANGE
    } else {
        IN_C
    };
    c.fill_rrect(
        Rect::new(bar.x, bar.y, (bar.w * used).max(bar.h), bar.h),
        3.0,
        fill,
    );
}

// ------------------------------------------------------------------ network

fn network_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let Some(net) = &data.net else { return };
    let rate = data.net_rate.unwrap_or_default();
    let info = data.net_info.as_ref();

    let (dash, rest) = cols.dash.split_top(DASH_H);
    let cells = dash.inset_xy(0.0, 14.0).columns(2, 8.0);
    for (half, (color, label, value)) in cells.iter().zip([
        (IN_C, "Download", text::rate(rate.rx_bps)),
        (OUT_C, "Upload", text::rate(rate.tx_bps)),
    ]) {
        let (value_rect, label_rect) = half.split_top(half.h * 0.62);
        c.text(
            &value,
            value_rect,
            &TextStyle::value()
                .tabular(true)
                .align(Align::Center)
                .color(palette::TEXT),
        );
        let label_style = TextStyle::caption().color(palette::TEXT_DIM);
        let text_w = c.measure(label, &label_style, label_rect.w).0;
        let lw = text_w + 11.0;
        let x = label_rect.center().x - lw / 2.0;
        // The dot and the word share one centre line; the word is centred
        // vertically in its band so the two never sit on different baselines.
        c.fill_circle(Point::new(x + 3.5, label_rect.center().y), 3.5, color);
        c.text_centered(
            label,
            Rect::new(x + 10.0, label_rect.y, text_w + 2.0, label_rect.h),
            &label_style,
        );
    }

    let up = info.map(|i| i.up).unwrap_or(true);
    let mut rows = vec![
        Row::plain("Interface", net.iface.clone()),
        Row::plain("Status", if up { "Connected" } else { "Offline" }.into()),
        Row::plain(
            "MAC",
            info.map(|i| i.mac.clone())
                .unwrap_or_else(|| PLACEHOLDER.into()),
        ),
    ];
    // The address follows the MAC; "Received" moved out because SINCE
    // STARTUP already carries it (the panel holds five rows).
    if let Some(ip) = info.and_then(|i| i.ipv4.clone()) {
        rows.push(Row::plain("IP", ip));
    }
    rows.push(Row::plain(
        "Link speed",
        info.and_then(|i| i.link_bps)
            .map(text::link)
            .unwrap_or_else(|| PLACEHOLDER.into()),
    ));
    details(c, rest, "DETAILS", &rows);

    let (head, chart) = cols.mid.split_top(SEP_H);
    separator(c, head, "USAGE HISTORY");
    chart_box(c, chart);
    if up {
        let down: Vec<f32> = data.history.values(Module::Network).collect();
        let upload: Vec<f32> = data.history.net_up().collect();
        let top = nice_ceiling(peak(&down).max(peak(&upload)));
        mirrored(
            c,
            chart,
            &chart::Mirror {
                up: &down,
                up_c: IN_C,
                down: &upload,
                down_c: OUT_C,
                label: &text::rate(top as f64),
                faint: palette::TEXT_FAINT,
            },
        );
    } else {
        c.text(
            "No network adapter is connected",
            chart,
            &TextStyle::caption()
                .color(palette::TEXT_FAINT)
                .align(Align::Center),
        );
    }

    let (head, rest) = cols.top.split_top(SEP_H);
    separator(c, head, "SINCE STARTUP");
    let (totals, rest) = rest.split_top(2.0 * DETAIL_H + 4.0);
    let rows = [
        Row::dot(IN_C, "Received", text::bytes(net.rx)),
        Row::dot(OUT_C, "Sent", text::bytes(net.tx)),
    ];
    for (row, rect) in rows.iter().zip(stack(totals, DETAIL_H)) {
        row.draw(c, rect);
    }
    let (head, rest) = rest.split_top(SEP_H);
    separator(c, head, "LAST MINUTE");
    let peak_text = |values: Vec<f32>| {
        if values.is_empty() {
            PLACEHOLDER.into()
        } else {
            text::rate(f64::from(peak(&values)))
        }
    };
    let rows = [
        Row::dot(
            IN_C,
            "Peak download",
            peak_text(data.history.values(Module::Network).collect()),
        ),
        Row::dot(
            OUT_C,
            "Peak upload",
            peak_text(data.history.net_up().collect()),
        ),
    ];
    for (row, rect) in rows.iter().zip(stack(rest, DETAIL_H)) {
        row.draw(c, rect);
    }
}

// ------------------------------------------------------------------ battery

fn battery_color(b: &battery::Battery) -> Color {
    let percent = b.capacity;
    if b.status == battery::Status::Charging || b.on_ac {
        palette::GREEN
    } else if percent <= 20.0 {
        palette::RED
    } else {
        palette::GREEN
    }
}

/// The battery's own column (gauge, level, health) for a given rectangle:
/// the Power page's empty right column, or its fallback page.
fn battery_panel(c: &mut impl Canvas, r: Rect, bat: &battery::Battery) {
    let percent = bat.capacity.min(100.0);
    let color = battery_color(bat);
    // No section title: the gauge and the percentage name it, and the column
    // is exactly five rows tall.
    let (dash, rest) = r.split_top(DASH_H);
    battery_glyph(
        c,
        Point::new(dash.center().x - 26.0, dash.center().y),
        percent,
        color,
        bat.on_ac,
    );
    c.text(
        &format!("{percent:.0}%"),
        Rect::new(
            dash.center().x + 12.0,
            dash.y,
            (dash.right() - dash.center().x - 12.0).max(0.0),
            dash.h,
        ),
        &TextStyle::display().tabular(true).color(palette::TEXT),
    );

    let state = match (bat.status, bat.on_ac) {
        (battery::Status::Charging, _) => "Charging",
        (_, false) => "Discharging",
        (_, true) if percent >= 99.0 => "Fully charged",
        (_, true) => "Not charging",
    };
    let mut rows = vec![
        Row::dot(color, "Level", format!("{percent:.0}%")),
        Row::plain(
            "Source",
            if bat.on_ac {
                "Power adapter"
            } else {
                "Battery"
            }
            .into(),
        ),
        Row::plain("State", state.into()),
    ];
    if let Some(health) = bat.health() {
        rows.push(Row::plain("Health", text::pct(health)));
    }
    match (bat.on_ac, bat.time_left_s) {
        (false, Some(s)) => rows.push(Row::plain("Time left", text::time_left(s))),
        _ => {
            if let Some(cycles) = bat.cycles.filter(|c| *c > 0) {
                rows.push(Row::plain("Cycles", cycles.to_string()));
            }
        }
    }
    details(c, rest, "DETAILS", &rows);
}

/// RAPL is the usual source of the power page; a machine without it still
/// shows the battery, with the draw column empty.
fn battery_power_page(c: &mut impl Canvas, data: &Data, bat: &battery::Battery, cols: &Cols) {
    battery_panel(c, cols.dash, bat);

    let (head, rest) = cols.mid.split_top(SEP_H);
    separator(c, head, "HEALTH");
    let (dial, rest) = rest.split_top(DASH_H);
    match bat.health() {
        Some(health) => {
            let ring = Ring {
                parts: vec![(health, battery_color(bat))],
                value: text::pct(health),
            };
            draw_ring(c, dial.center(), RING.min(dial.h - 8.0), &ring);
        }
        None => c.text(
            "Health not reported",
            dial,
            &TextStyle::footnote()
                .color(palette::TEXT_FAINT)
                .align(Align::Center),
        ),
    }
    let wh = |mwh: Option<f64>| {
        mwh.map(|v| format!("{:.1} Wh", v / 1000.0))
            .unwrap_or_else(|| PLACEHOLDER.into())
    };
    let rows = [
        Row::plain("Full charge", wh(bat.full_mwh)),
        Row::plain("Design", wh(bat.design_mwh)),
    ];
    for (row, rect) in rows.iter().zip(stack(rest.inset_xy(0.0, 4.0), DETAIL_H)) {
        row.draw(c, rect);
    }

    let (head, rest) = cols.top.split_top(SEP_H);
    separator(c, head, "POWER");
    let mut rows = Vec::new();
    if let Some(watts) = data.power_w {
        rows.push(Row::dot(CORE_W_C, "Package", text::watts(watts)));
    }
    if let Some(w) = data.gpu.as_ref().and_then(|gpu| gpu.watts) {
        rows.push(Row::dot(palette::PURPLE, "GPU", text::watts(w)));
    }
    rows.push(Row::plain("Source", "RAPL".into()));
    for (row, rect) in rows.iter().zip(stack(rest, DETAIL_H)) {
        row.draw(c, rect);
    }
}

/// Stats' battery: an outline with the charge in it (`system.rs:690-700`).
fn battery_glyph(c: &mut impl Canvas, center: Point, percent: f32, color: Color, plugged: bool) {
    let body = Rect::from_center(Point::new(center.x - 3.0, center.y), 78.0, 38.0);
    c.stroke_rrect(body, 9.0, Color::rgba(255, 255, 255, 115), 2.0);
    c.fill_rrect(
        Rect::new(body.right() + 3.0, center.y - 6.0, 4.0, 12.0),
        2.0,
        Color::rgba(255, 255, 255, 115),
    );
    let inner = body.inset_xy(4.0, 4.0);
    let w = inner.w * (percent / 100.0);
    if w > 0.5 {
        c.fill_rrect(Rect::new(inner.x, inner.y, w.max(8.0), inner.h), 6.0, color);
    }
    if plugged {
        c.fill_circle(inner.center(), 5.0, palette::TEXT);
    }
}

// ------------------------------------------------------------------ power

fn power_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let Some(watts) = data.power_w else {
        // No RAPL: one page still shows the battery.
        if let Some(bat) = &data.battery {
            battery_power_page(c, data, bat, cols);
        }
        return;
    };
    let gpu_w = data.gpu.as_ref().and_then(|gpu| gpu.watts);
    let ring = Ring {
        parts: vec![((watts / 125.0).clamp(0.0, 1.0), CORE_W_C)],
        value: text::watts(watts),
    };
    let left = Gauge {
        frac: Some((watts / 125.0).clamp(0.0, 1.0)),
        value: text::watts(watts),
        label: "CPU",
        color: CORE_W_C,
    };
    let right = match gpu_w {
        Some(w) => Gauge {
            frac: Some((w / 125.0).clamp(0.0, 1.0)),
            value: text::watts(w),
            label: "GPU",
            color: palette::PURPLE,
        },
        None => Gauge::unknown("GPU"),
    };
    let (dash, rest) = cols.dash.split_top(DASH_H);
    dashboard(c, dash, &left, &ring, &right);

    let mut rows = vec![Row::dot(CORE_W_C, "Package", text::watts(watts))];
    if let Some(w) = gpu_w {
        rows.push(Row::dot(palette::PURPLE, "GPU", text::watts(w)));
    }
    rows.push(Row::plain("Source", "RAPL".into()));
    details(c, rest, "WHERE IT GOES", &rows);

    let (chart, sub) = history_column(c, cols.mid, "POWER HISTORY", "SHARE");
    chart_box(c, chart);
    let top = (watts * 1.5).clamp(10.0, 60.0);
    plot(
        c,
        &minute(data, Module::Power),
        top,
        ACCENT,
        chart.inset_xy(1.0, 1.0),
        Fill::Gradient,
    );
    c.text(
        &text::watts(top),
        Rect::new(chart.x + 7.0, chart.y + 3.0, 60.0, 14.0),
        &TextStyle::caption()
            .tabular(true)
            .color(palette::TEXT_FAINT),
    );
    let bars = match gpu_w {
        Some(gpu) if watts + gpu > 0.0 => vec![
            (watts / (watts + gpu), CORE_W_C, "CPU"),
            (gpu / (watts + gpu), palette::PURPLE, "GPU"),
        ],
        _ => vec![(1.0, CORE_W_C, "CPU")],
    };
    labelled_bars(c, sub, &bars);

    // The column was empty: the cell's own reading lives here now.
    if let Some(bat) = &data.battery {
        battery_panel(c, cols.top, bat);
    }
}

// ------------------------------------------------------------------ fan

/// RPM per fan, the preset the firmware runs and the temperatures behind the
/// curve. The picker itself lives in the Settings window, where a click can
/// reach the helper.
fn fan_page(c: &mut impl Canvas, data: &Data, cols: &Cols) {
    let cpu_fan = data
        .fans
        .iter()
        .find(|fan| fan.label.eq_ignore_ascii_case("cpu_fan"))
        .or_else(|| data.fans.first());
    let gpu_fan = data
        .fans
        .iter()
        .find(|fan| fan.label.eq_ignore_ascii_case("gpu_fan"));

    let (dash, rest) = cols.dash.split_top(DASH_H);
    let cells = dash.inset_xy(0.0, 14.0).columns(2, 8.0);
    for (half, (label, fan)) in cells
        .iter()
        .zip([("CPU fan", cpu_fan), ("GPU fan", gpu_fan)])
    {
        let (value_rect, label_rect) = half.split_top(half.h * 0.62);
        let value = fan
            .map(|fan| fan.rpm.to_string())
            .unwrap_or_else(|| PLACEHOLDER.into());
        c.text(
            &value,
            value_rect,
            &TextStyle::value()
                .tabular(true)
                .align(Align::Center)
                .color(palette::TEXT),
        );
        c.text_centered(
            label,
            label_rect,
            &TextStyle::caption()
                .align(Align::Center)
                .color(palette::TEXT_DIM),
        );
    }

    let mut rows = Vec::new();
    if let Some(state) = &data.fan_state {
        rows.push(Row::plain(
            "Preset",
            notch_core::data::fan::preset_title(&state.preset).into(),
        ));
        rows.push(Row::plain(
            "Curve",
            if state.auto { "Automatic" } else { "Custom" }.into(),
        ));
    }
    if let Some(temp) = data.cpu_temp_c {
        rows.push(Row::plain("CPU temp", format!("{temp:.0}°C")));
    }
    if let Some(temp) = data.gpu.as_ref().and_then(|gpu| gpu.temp_c) {
        rows.push(Row::plain("GPU temp", format!("{temp:.0}°C")));
    }
    details(c, rest, "DETAILS", &rows);

    let (head, area) = cols.mid.split_top(SEP_H);
    separator(c, head, "FAN PROFILE");
    match &data.fan_state {
        Some(state) if state.available => {
            let active = notch_core::data::fan::PRESETS
                .iter()
                .position(|preset| *preset == state.preset)
                .unwrap_or(0);
            for (i, (preset, row)) in fan_rows(area).into_iter().enumerate() {
                if i == active {
                    c.fill_rrect(row, 6.0, palette::SURFACE_HOVER);
                }
                c.text_centered(
                    notch_core::data::fan::preset_title(preset),
                    Rect::new(row.x + 8.0, row.y, row.w - 16.0, row.h),
                    &TextStyle::body().color(if i == active {
                        palette::TEXT
                    } else {
                        palette::TEXT_DIM
                    }),
                );
            }
        }
        _ => c.text(
            "Fan helper not found",
            area,
            &TextStyle::caption()
                .align(Align::Center)
                .color(palette::TEXT_FAINT),
        ),
    }

    let (head, rest) = cols.top.split_top(SEP_H);
    separator(c, head, "FANS");
    let rows: Vec<Row> = data
        .fans
        .iter()
        .map(|fan| {
            Row::plain(
                notch_core::data::fans::short_label(&fan.label),
                format!("{} RPM", fan.rpm),
            )
        })
        .collect();
    for (row, rect) in rows.iter().zip(stack(rest, DETAIL_H)) {
        row.draw(c, rect);
    }
}

/// The preset rows in the Fan page's middle column: a list reads better
/// than five cramped segments at this width.
fn fan_rows(area: Rect) -> Vec<(&'static str, Rect)> {
    notch_core::data::fan::PRESETS
        .iter()
        .enumerate()
        .map(|(i, preset)| {
            (
                *preset,
                Rect::new(
                    area.x + 6.0,
                    area.y + 8.0 + i as f32 * 26.0,
                    (area.w - 12.0).max(0.0),
                    24.0,
                ),
            )
        })
        .collect()
}

/// The preset under a press on the Fan page, when the helper is there.
pub fn fan_preset_at(body: Rect, data: &Data, at: Point) -> Option<&'static str> {
    if !data.fan_state.as_ref().is_some_and(|state| state.available) {
        return None;
    }
    let content = content_rect(body);
    let panel = Rect::new(
        content.x,
        content.y + STRIP_H + STRIP_GAP,
        content.w,
        (content.h - STRIP_H - STRIP_GAP).max(0.0),
    );
    let cols = Cols::new(panel);
    let (_, area) = cols.mid.split_top(SEP_H);
    fan_rows(area)
        .into_iter()
        .find(|(_, row)| row.contains(at))
        .map(|(preset, _)| preset)
}

// ------------------------------------------------------------------ processes

#[derive(Clone, Copy)]
enum ProcessKind {
    Cpu,
    Memory,
    Io,
}

/// The processes using the most, with the reference's fallback icon
/// (`processes`, `system.rs:1152-1175`; `draw_app_icon` `:1177-1195`).
fn processes(
    c: &mut impl Canvas,
    r: Rect,
    list: &[procs::Process],
    kind: ProcessKind,
    empty: &str,
) {
    let (head, rest) = r.split_top(SEP_H);
    separator(c, head, "TOP PROCESSES");
    let list_area = rest;
    if list.is_empty() {
        c.text(
            empty,
            list_area.split_top(PROC_H).0,
            &TextStyle::footnote().color(palette::TEXT_FAINT),
        );
    }

    let value_style = TextStyle::footnote()
        .tabular(true)
        .align(Align::Right)
        .color(palette::TEXT_DIM);
    for (process, row) in list.iter().zip(stack(list_area, PROC_H)) {
        app_icon(c, Rect::new(row.x, row.center().y - 8.0, 16.0, 16.0));
        let value = match kind {
            ProcessKind::Cpu => text::app_cpu(process.cpu),
            ProcessKind::Memory => text::bytes(process.rss),
            ProcessKind::Io => text::rate(process.io_bps as f64),
        };
        let value_w = c.measure(&value, &value_style, 200.0).0;
        c.text(
            &value,
            Rect::new(row.right() - value_w - 2.0, row.y, value_w + 2.0, row.h),
            &value_style,
        );
        let name_x = row.x + 16.0 + 7.0;
        c.text(
            &process.name,
            Rect::new(
                name_x,
                row.y,
                (row.right() - value_w - 8.0 - name_x).max(0.0),
                row.h,
            ),
            &TextStyle::footnote().color(palette::TEXT),
        );
    }
}

/// Linux has no shell thumbnails. The reference's own fallback is a generic
/// app mark in dim ink (`Icon::App`); every row gets that, not a guess at an
/// icon this machine cannot supply.
fn app_icon(c: &mut impl Canvas, r: Rect) {
    icons::draw(c, Icon::App, r, palette::TEXT_DIM);
}

fn heat_color(c: f32) -> Color {
    if c >= 85.0 {
        palette::RED
    } else if c >= 70.0 {
        palette::ORANGE
    } else {
        palette::GREEN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notch_core::data::battery::Status;
    use notch_core::data::cpu::Usage;
    use notch_core::data::disks::Drive;
    use notch_core::data::net::Counters;

    fn sample() -> Data {
        Data {
            pressure: None,
            fans: Vec::new(),
            fan_state: None,
            top_io: Vec::new(),
            io_sampled: false,
            cpu: Some(Usage {
                load: 0.25,
                user: 0.15,
                system: 0.10,
                cores: vec![0.5; 16],
            }),
            mem: Some(mem::Reading {
                total: 15_582_248,
                available: 7_578_060,
                ..Default::default()
            }),
            drives: vec![Drive {
                device: "/dev/nvme0n1p5".into(),
                mount: "/".into(),
                total: 173_000_000_000,
                used: 107_000_000_000,
                available: 58_000_000_000,
            }],
            net: Some(Counters {
                iface: "eno1".into(),
                rx: 549_329_469,
                tx: 92_991_317,
            }),
            net_rate: Some(net::Rate {
                rx_bps: 1_200_000.0,
                tx_bps: 80_000.0,
            }),
            net_info: Some(net::Info {
                ipv4: None,
                mac: "3C:22:FB:0A:11:9E".into(),
                link_bps: Some(867_000_000),
                up: true,
            }),
            disk_rate: Some(diskio::Rate {
                read_bps: 1_500_000.0,
                write_bps: 400_000.0,
            }),
            battery: Some(battery::Battery {
                capacity: 91.0,
                status: Status::NotCharging,
                watts: None,
                on_ac: true,
                full_mwh: Some(45_000.0),
                design_mwh: Some(52_000.0),
                cycles: Some(120),
                time_left_s: None,
            }),
            gpu: None,
            power_w: None,
            cpu_temp_c: Some(54.0),
            cpu_mhz: Some(3400),
            cpu_base_mhz: Some(2600),
            uptime_s: Some(3600),
            top_cpu: Vec::new(),
            top_mem: Vec::new(),
            history: History::default(),
        }
    }

    #[test]
    fn chips_share_the_strip_exactly() {
        let strip = Rect::new(38.0, 50.0, 584.0, 40.0);
        for n in 1..=8 {
            let rects = chip_rects(strip, n);
            assert_eq!(rects.len(), n);
            assert!((rects.last().unwrap().right() - strip.right()).abs() < 0.01);
            for pair in rects.windows(2) {
                assert!((pair[1].x - pair[0].right() - CHIP_GAP).abs() < 0.01);
            }
        }
        assert!(chip_rects(strip, 0).is_empty());
    }

    #[test]
    fn unavailable_modules_are_left_out_and_chips_lead_with_their_value() {
        let data = sample();
        let offered: Vec<Module> = Module::ALL
            .into_iter()
            .filter(|m| m.available(&data))
            .collect();
        assert_eq!(
            offered,
            vec![
                Module::Cpu,
                Module::Memory,
                Module::Drives,
                Module::Network,
                Module::Power
            ]
        );
        assert_eq!(chip_value(&data, Module::Cpu).0, "25%");
        assert_eq!(chip_value(&data, Module::Network).0, "1.1 MB/s");
        assert_eq!(chip_value(&data, Module::Power).0, "91%");
    }

    #[test]
    fn a_press_on_a_fan_preset_finds_it() {
        let mut data = sample();
        data.fans = vec![notch_core::data::fans::Fan {
            label: "cpu_fan".into(),
            rpm: 3400,
        }];
        data.fan_state = Some(notch_core::data::fan::FanState {
            available: true,
            preset: "balanced".into(),
            auto: false,
            error: false,
        });
        let body = Rect::new(20.0, 0.0, 620.0, 324.0);
        let content = content_rect(body);
        let panel = Rect::new(
            content.x,
            content.y + STRIP_H + STRIP_GAP,
            content.w,
            content.h - STRIP_H - STRIP_GAP,
        );
        let cols = Cols::new(panel);
        let (_, area) = cols.mid.split_top(SEP_H);
        for (preset, row) in fan_rows(area) {
            assert_eq!(fan_preset_at(body, &data, row.center()), Some(preset));
        }
        data.fan_state.as_mut().unwrap().available = false;
        let (_, row) = fan_rows(area).first().copied().unwrap();
        assert_eq!(fan_preset_at(body, &data, row.center()), None);
    }

    #[test]
    fn a_fan_module_appears_when_the_machine_reports_fans() {
        let mut data = sample();
        data.fans = vec![notch_core::data::fans::Fan {
            label: "cpu_fan".into(),
            rpm: 3400,
        }];
        assert!(Module::Fan.available(&data));
        assert_eq!(chip_value(&data, Module::Fan).0, "3400 RPM");
    }

    #[test]
    fn the_page_hides_everything_until_the_first_reading() {
        assert!(Data::default().is_empty());
        // Memory alone is not a full reading: the CPU is what the page waits for.
        let partial = Data {
            mem: Some(mem::Reading::default()),
            ..Default::default()
        };
        assert!(partial.is_empty());
        assert!(!sample().is_empty());
    }

    #[test]
    fn a_click_finds_the_chip_it_lands_on() {
        let data = sample();
        let body = Rect::new(20.0, 0.0, 620.0, 324.0);
        let content = content_rect(body);
        let strip = Rect::new(content.x, content.y, content.w, STRIP_H);
        let offered: Vec<Module> = Module::ALL
            .into_iter()
            .filter(|m| m.available(&data))
            .collect();

        for (module, rect) in offered.iter().zip(chip_rects(strip, offered.len())) {
            assert_eq!(chip_at(body, &data, rect.center()), Some(*module));
        }
        // Above the strip is the header, not a chip.
        assert_eq!(chip_at(body, &data, Point::new(300.0, 20.0)), None);
    }

    #[test]
    fn the_columns_match_the_reference() {
        let cols = Cols::new(Rect::new(38.0, 100.0, 584.0, 206.0));
        assert_eq!(cols.dash.w, 182.0);
        assert_eq!(cols.top.w, 172.0);
        assert!((cols.mid.w - 198.0).abs() < 0.001, "mid {}", cols.mid.w);
        assert!((cols.dash.x - 38.0).abs() < 0.001);
        assert!((cols.mid.x - (38.0 + 182.0 + 16.0)).abs() < 0.001);
        assert!((cols.top.right() - 622.0).abs() < 0.001);
    }

    #[test]
    fn a_network_chart_scales_to_its_own_peak_and_the_rest_do_not() {
        assert_eq!(Module::Cpu.chart_top(0.8), 1.0);
        assert_eq!(Module::Network.chart_top(2_400_000.0), 2_400_000.0);
        assert_eq!(Module::Network.chart_top(0.0), 1024.0, "never a zero scale");
        assert_eq!(Module::Power.chart_top(10.0), 60.0);
    }

    #[test]
    fn mode_rows_fit_their_column() {
        // Eight process rows of 22 DIP fit under a 20 DIP title in 206.
        let col = Rect::new(0.0, 0.0, TOP_W, 206.0);
        let (head, rest) = col.split_top(SEP_H);
        assert_eq!(head.h, 20.0);
        assert_eq!(stack(rest, PROC_H).len(), 8);
    }
}
