//! Which panes are shown, in what order and at what size. Saved as plain text next to the exe.

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Pane {
    Fps,
    FrameTime,
    GpuLoad,
    GpuTemp,
    CpuLoad,
    CpuTemp,
    Temps,
    Vram,
    Ram,
    GpuPower,
    Latency,
    GpuClock,
    Network,
    Preview,
}

pub const ALL: [Pane; 14] = [
    Pane::Fps,
    Pane::FrameTime,
    Pane::GpuLoad,
    Pane::GpuTemp,
    Pane::CpuLoad,
    Pane::CpuTemp,
    Pane::Temps,
    Pane::Vram,
    Pane::Ram,
    Pane::GpuPower,
    Pane::Latency,
    Pane::GpuClock,
    Pane::Network,
    Pane::Preview,
];

impl Pane {
    pub fn id(self) -> &'static str {
        match self {
            Pane::Fps => "fps",
            Pane::FrameTime => "frametime",
            Pane::GpuLoad => "gpu_load",
            Pane::GpuTemp => "gpu_temp",
            Pane::CpuLoad => "cpu_load",
            Pane::CpuTemp => "cpu_temp",
            Pane::Temps => "temps",
            Pane::Vram => "vram",
            Pane::Ram => "ram",
            Pane::GpuPower => "gpu_power",
            Pane::Latency => "latency",
            Pane::GpuClock => "gpu_clock",
            Pane::Network => "network",
            Pane::Preview => "preview",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Pane::Fps => "FPS and lows",
            Pane::FrameTime => "Frame time graph",
            Pane::GpuLoad => "GPU load",
            Pane::GpuTemp => "GPU temperature",
            Pane::CpuLoad => "CPU load",
            Pane::CpuTemp => "CPU temperature",
            Pane::Temps => "All temperatures",
            Pane::Vram => "VRAM",
            Pane::Ram => "System RAM",
            Pane::GpuPower => "GPU power",
            Pane::Latency => "Display latency",
            Pane::GpuClock => "GPU clock",
            Pane::Network => "Network",
            Pane::Preview => "Game preview",
        }
    }
    fn from_id(s: &str) -> Option<Pane> {
        ALL.iter().copied().find(|p| p.id() == s)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub pane: Pane,
    pub visible: bool,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub columns: usize,
    pub items: Vec<Item>,
}

impl Default for Layout {
    fn default() -> Self {
        let it = |pane, visible, w, h| Item { pane, visible, w, h };
        Layout {
            columns: 4,
            items: vec![
                it(Pane::Fps, true, 2, 1),
                it(Pane::GpuLoad, true, 1, 1),
                it(Pane::GpuTemp, true, 1, 1),
                it(Pane::FrameTime, true, 2, 1),
                it(Pane::CpuLoad, true, 1, 1),
                it(Pane::CpuTemp, true, 1, 1),
                it(Pane::Temps, true, 2, 1),
                it(Pane::Vram, true, 1, 1),
                it(Pane::Ram, true, 1, 1),
                it(Pane::GpuPower, true, 1, 1),
                it(Pane::Latency, true, 1, 1),
                it(Pane::GpuClock, true, 1, 1),
                it(Pane::Network, true, 1, 1),
                it(Pane::Preview, false, 2, 2),
            ],
        }
    }
}

fn path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("layout.txt")))
        .unwrap_or_else(|| PathBuf::from("layout.txt"))
}

impl Layout {
    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(path()) else { return Layout::default() };
        let mut l = Layout { columns: 4, items: Vec::new() };
        for line in text.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            match f.as_slice() {
                ["columns", n] => l.columns = n.parse().unwrap_or(4).clamp(1, 8),
                [id, vis, w, h] => {
                    if let Some(pane) = Pane::from_id(id) {
                        if !l.items.iter().any(|i| i.pane == pane) {
                            l.items.push(Item {
                                pane,
                                visible: *vis == "1",
                                w: w.parse().unwrap_or(1).clamp(1, 8),
                                h: h.parse().unwrap_or(1).clamp(1, 4),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        // Panes added in a later version appear at the end, hidden.
        for d in Layout::default().items {
            if !l.items.iter().any(|i| i.pane == d.pane) {
                l.items.push(Item { visible: false, ..d });
            }
        }
        l
    }

    pub fn save(&self) {
        let mut s = format!("columns {}\n", self.columns);
        for i in &self.items {
            s += &format!("{} {} {} {}\n", i.pane.id(), if i.visible { 1 } else { 0 }, i.w, i.h);
        }
        let _ = std::fs::write(path(), s);
    }

    /// Dense grid packing: returns (pane, col, row, w, h) and the number of rows used.
    pub fn pack(&self) -> (Vec<(Pane, usize, usize, usize, usize)>, usize) {
        let cols = self.columns.max(1);
        let mut grid: Vec<Vec<bool>> = Vec::new();
        let mut out = Vec::new();
        let mut rows = 0;
        for it in self.items.iter().filter(|i| i.visible) {
            let w = it.w.min(cols);
            let h = it.h;
            let mut r = 0;
            'search: loop {
                while grid.len() < r + h {
                    grid.push(vec![false; cols]);
                }
                for c in 0..=cols - w {
                    let free = (r..r + h).all(|rr| (c..c + w).all(|cc| !grid[rr][cc]));
                    if free {
                        for rr in r..r + h {
                            for cc in c..c + w {
                                grid[rr][cc] = true;
                            }
                        }
                        out.push((it.pane, c, r, w, h));
                        rows = rows.max(r + h);
                        break 'search;
                    }
                }
                r += 1;
            }
        }
        (out, rows)
    }

    pub fn move_before(&mut self, src: Pane, dst: Pane) {
        let Some(si) = self.items.iter().position(|i| i.pane == src) else { return };
        let item = self.items.remove(si);
        let di = self.items.iter().position(|i| i.pane == dst).unwrap_or(self.items.len());
        let di = if si <= di { di + 1 } else { di };
        self.items.insert(di.min(self.items.len()), item);
    }
}
