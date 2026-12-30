//! Device sensors and optional per-process NVIDIA allocations. Never launch vendor tools or walk process
//! file descriptors for engine metrics.
mod nvml;

use nvml::Nvml;
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

#[derive(Default)]
pub struct Sample {
    pub usage: u32,
    pub model: String,
    pub source: &'static str,
    pub vram: Option<(u64, u64)>,
    pub shared: Option<u64>,
    pub temperature: Option<f64>,
    pub memory_activity: Option<u32>,
    pub encode: Option<u32>,
    pub decode: Option<u32>,
}

fn read<T: FromStr>(path: &Path) -> Option<T> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

struct Drm {
    model: String,
    busy: PathBuf,
    memory_busy: Option<PathBuf>,
    vram_used: Option<PathBuf>,
    vram_total: Option<u64>,
    gtt_used: Option<PathBuf>,
    temperature: Option<PathBuf>,
}

impl Drm {
    fn detect(device: &Path, model: String) -> Option<Self> {
        let attribute = |name| {
            let path = device.join(name);
            path.exists().then_some(path)
        };
        let busy = attribute("gpu_busy_percent")?;
        // Use the GPU's own hwmon, never a global sensor or junction/VRAM input.
        let temperature = fs::read_dir(device.join("hwmon")).ok().and_then(|entries| {
            entries.flatten().find_map(|hw| {
                let path = hw.path();
                if let Some(label) = read::<String>(&path.join("temp1_label"))
                    && !matches!(label.as_str(), "edge" | "GPU" | "gpu")
                {
                    return None;
                }
                let input = path.join("temp1_input");
                input.exists().then_some(input)
            })
        });
        Some(Self {
            model,
            busy,
            memory_busy: attribute("mem_busy_percent"),
            vram_used: attribute("mem_info_vram_used"),
            vram_total: read(&device.join("mem_info_vram_total")),
            gtt_used: attribute("mem_info_gtt_used"),
            temperature,
        })
    }

    fn sample(&self, usage: u32) -> Sample {
        Sample {
            usage,
            model: self.model.clone(),
            source: "DRM",
            memory_activity: self.memory_busy.as_deref().and_then(read),
            vram: self
                .vram_used
                .as_deref()
                .and_then(read)
                .zip(self.vram_total),
            // AMDGPU GTT allocations use system memory. The aperture size
            // isn't a physical memory total.
            shared: self.gtt_used.as_deref().and_then(read),
            temperature: self
                .temperature
                .as_deref()
                .and_then(read::<i64>)
                .map(|v| v as f64 / 1000.),
            ..Default::default()
        }
    }
}

pub struct Gpu {
    pub model: String,
    cards: Vec<Drm>,
    nvml: Option<Nvml>,
    nvml_pending: bool,
}

fn single_nvidia_model() -> Option<String> {
    let mut devices = fs::read_dir("/proc/driver/nvidia/gpus").ok()?;
    let path = devices.next()?.ok()?.path().join("information");
    if devices.next().is_some() {
        return None;
    }
    fs::read_to_string(path)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("Model:").map(|s| s.trim().to_owned()))
}

impl Gpu {
    pub fn detect() -> Self {
        Self::from_drm(Path::new("/sys/class/drm"))
    }

    fn from_drm(root: &Path) -> Self {
        let mut cards = vec![];
        let mut nvidia = false;
        if let Ok(entries) = fs::read_dir(root) {
            for card in entries.flatten() {
                let Ok(name) = card.file_name().into_string() else {
                    continue;
                };
                if name
                    .strip_prefix("card")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_none()
                {
                    continue;
                }
                let device = card.path().join("device");
                nvidia |= read::<String>(&device.join("vendor")).as_deref() == Some("0x10de");
                if let Some(card) = Drm::detect(&device, name) {
                    cards.push(card);
                }
            }
        }
        // NVML can map the full CUDA runtime. Discover the card cheaply and
        // open the driver once, on a worker, when a GPU view actually needs it.
        Self {
            model: String::new(),
            cards,
            nvml: None,
            nvml_pending: nvidia,
        }
    }

    pub fn pending(&self) -> bool {
        self.nvml_pending
    }

    pub fn activate(&mut self) {
        if std::mem::take(&mut self.nvml_pending) {
            self.nvml = Nvml::open();
            if self.nvml.is_some() && self.cards.is_empty() {
                self.model = single_nvidia_model().unwrap_or_default();
            }
        }
    }

    pub fn allocations(&mut self) -> std::collections::HashMap<u32, u64> {
        self.activate();
        self.nvml
            .as_ref()
            .map(Nvml::allocations)
            .unwrap_or_default()
    }

    pub fn sample(&self) -> Option<Sample> {
        // Only read optional sensors for the device supplying the graph.
        let drm = self
            .cards
            .iter()
            .filter_map(|card| Some((card, read::<u32>(&card.busy)?)))
            .filter(|&(_, usage)| usage <= 100)
            .max_by_key(|&(_, usage)| usage);
        self.nvml
            .as_ref()
            .and_then(|nvml| nvml.busiest(drm.map_or(0, |(_, usage)| usage), &self.model))
            .or_else(|| drm.map(|(card, usage)| card.sample(usage)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovering_nvidia_does_not_open_the_driver() {
        let root = std::env::temp_dir().join(format!("a5os-monitor-nv-{}", std::process::id()));
        let device = root.join("card1/device");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("vendor"), "0x10de\n").unwrap();
        let gpu = Gpu::from_drm(&root);
        assert!(gpu.pending());
        assert!(gpu.sample().is_none());
        assert!(gpu.nvml.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn drm_keeps_sensors_with_the_busiest_valid_card() {
        let root = std::env::temp_dir().join(format!("a5os-monitor-gpu-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let card = |name: &str, usage| {
            let device = root.join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("gpu_busy_percent"), usage).unwrap();
            device
        };
        card("card0-DP-1", "99");
        let first = card("card0", "45\n");
        let second = card("card1", "83\n");
        card("card2", "117");
        for (attr, value) in [
            ("mem_info_vram_used", "2048"),
            ("mem_info_vram_total", "8192"),
            ("mem_info_gtt_used", "1024"),
            ("mem_busy_percent", "24"),
        ] {
            fs::write(second.join(attr), value).unwrap();
        }
        let sensor = second.join("hwmon/hwmon8");
        fs::create_dir_all(&sensor).unwrap();
        fs::write(sensor.join("temp1_label"), "edge\n").unwrap();
        fs::write(sensor.join("temp1_input"), "47500").unwrap();
        let mut gpu = Gpu::from_drm(&root);
        assert!(gpu.allocations().is_empty());
        let sample = gpu.sample().unwrap();
        assert_eq!(sample.model, "card1");
        assert_eq!(sample.usage, 83);
        assert_eq!(sample.memory_activity, Some(24));
        assert_eq!(sample.vram, Some((2048, 8192)));
        assert_eq!(sample.shared, Some(1024));
        assert_eq!(sample.temperature, Some(47.5));
        assert_eq!(sample.encode, None);

        fs::remove_file(second.join("gpu_busy_percent")).unwrap();
        let sample = gpu.sample().unwrap();
        assert_eq!(sample.usage, 45);
        assert_eq!(sample.temperature, None);
        assert_eq!(sample.shared, None);
        assert_eq!(sample.vram, None);
        fs::write(first.join("gpu_busy_percent"), "bad").unwrap();
        assert!(gpu.sample().is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
