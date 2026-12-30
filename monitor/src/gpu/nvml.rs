//! Optional NVML bindings. An older driver can still provide basic utilization.
use super::Sample;
use libloading::Library;
use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};

type Device = *mut c_void;
type Processes = unsafe extern "C" fn(Device, *mut u32, *mut ProcessInfo) -> i32;

// nvmlProcessInfo_t for the v3 graphics and compute queries.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct ProcessInfo {
    pid: u32,
    used_gpu_memory: u64,
    gpu_instance_id: u32,
    compute_instance_id: u32,
}

// A graphics process may also have a compute context on the same GPU.
// Both lists report its full allocation on that device.
fn merge_allocations(device: &mut HashMap<u32, u64>, records: &[ProcessInfo]) {
    for record in records {
        if record.used_gpu_memory != u64::MAX {
            let bytes = device.entry(record.pid).or_default();
            *bytes = (*bytes).max(record.used_gpu_memory);
        }
    }
}

type Engine = unsafe extern "C" fn(Device, *mut u32, *mut u32) -> i32;

#[repr(C)]
#[derive(Default)]
struct Utilization {
    gpu: u32,
    memory: u32,
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
#[derive(Default)]
struct MemoryV2 {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}

pub(super) struct Nvml {
    count: unsafe extern "C" fn(*mut u32) -> i32,
    device: unsafe extern "C" fn(u32, *mut Device) -> i32,
    rates: unsafe extern "C" fn(Device, *mut Utilization) -> i32,
    name: Option<unsafe extern "C" fn(Device, *mut c_char, u32) -> i32>,
    memory: Option<unsafe extern "C" fn(Device, *mut Memory) -> i32>,
    memory_v2: Option<unsafe extern "C" fn(Device, *mut MemoryV2) -> i32>,
    temperature: Option<unsafe extern "C" fn(Device, u32, *mut u32) -> i32>,
    encode: Option<Engine>,
    decode: Option<Engine>,
    graphics: Option<Processes>,
    compute: Option<Processes>,
    shutdown: unsafe extern "C" fn() -> i32,
    _library: Library,
}

impl Nvml {
    pub(super) fn open() -> Option<Self> {
        // SAFETY: resolve the public Linux NVML ABI. Resolve required symbols
        // before initialization and keep the library loaded until after shutdown.
        unsafe {
            let lib = Library::new("libnvidia-ml.so.1").ok()?;
            let init = *lib
                .get::<unsafe extern "C" fn() -> i32>(b"nvmlInit_v2")
                .ok()?;
            let count = *lib.get(b"nvmlDeviceGetCount_v2").ok()?;
            let device = *lib.get(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let rates = *lib.get(b"nvmlDeviceGetUtilizationRates").ok()?;
            let shutdown = *lib.get(b"nvmlShutdown").ok()?;
            if init() != 0 {
                return None;
            }
            Some(Self {
                count,
                device,
                rates,
                name: lib.get(b"nvmlDeviceGetName").ok().map(|s| *s),
                memory: lib.get(b"nvmlDeviceGetMemoryInfo").ok().map(|s| *s),
                memory_v2: lib.get(b"nvmlDeviceGetMemoryInfo_v2").ok().map(|s| *s),
                temperature: lib.get(b"nvmlDeviceGetTemperature").ok().map(|s| *s),
                encode: lib.get(b"nvmlDeviceGetEncoderUtilization").ok().map(|s| *s),
                decode: lib.get(b"nvmlDeviceGetDecoderUtilization").ok().map(|s| *s),
                graphics: lib
                    .get(b"nvmlDeviceGetGraphicsRunningProcesses_v3")
                    .ok()
                    .map(|s| *s),
                compute: lib
                    .get(b"nvmlDeviceGetComputeRunningProcesses_v3")
                    .ok()
                    .map(|s| *s),
                shutdown,
                _library: lib,
            })
        }
    }

    pub(super) fn allocations(&self) -> HashMap<u32, u64> {
        let mut totals = HashMap::<u32, u64>::new();
        let mut count = 0;
        // SAFETY: handles are borrowed from the live session. Each v3 query
        // receives the capacity in records and an array of matching C structs.
        unsafe {
            if (self.count)(&mut count) != 0 {
                return totals;
            }
            let mut records = [ProcessInfo::default(); 512];
            let mut per_device = HashMap::new();
            for index in 0..count {
                let mut device = std::ptr::null_mut();
                if (self.device)(index, &mut device) != 0 || device.is_null() {
                    continue;
                }
                for query in [self.graphics, self.compute].into_iter().flatten() {
                    let mut n = records.len() as u32;
                    if query(device, &mut n, records.as_mut_ptr()) == 0
                        && let Some(entries) = records.get(..n as usize)
                    {
                        merge_allocations(&mut per_device, entries);
                    }
                }
                for (pid, bytes) in per_device.drain() {
                    let total = totals.entry(pid).or_default();
                    *total = total.saturating_add(bytes);
                }
            }
        }
        totals
    }

    pub(super) fn busiest(&self, minimum: u32, cached_name: &str) -> Option<Sample> {
        let mut count = 0;
        // SAFETY: each output has the corresponding NVML type and is read
        // only on success. Device handles are borrowed during initialization.
        unsafe {
            if (self.count)(&mut count) != 0 {
                return None;
            }
            let (device, rates) = (0..count)
                .filter_map(|index| {
                    let mut device = std::ptr::null_mut();
                    let mut rates = Utilization::default();
                    ((self.device)(index, &mut device) == 0
                        && !device.is_null()
                        && (self.rates)(device, &mut rates) == 0
                        && (minimum..=100).contains(&rates.gpu))
                    .then_some((device, rates))
                })
                .max_by_key(|(_, rates)| rates.gpu)?;

            let mut model = [0u8; 96];
            let name = if count == 1 && !cached_name.is_empty() {
                cached_name.to_owned()
            } else if let Some(get) = self.name
                && get(device, model.as_mut_ptr().cast(), model.len() as u32) == 0
                && let Ok(s) = CStr::from_bytes_until_nul(&model)
            {
                s.to_string_lossy().into_owned()
            } else {
                String::new()
            };
            let engine = |get: Engine| {
                let (mut value, mut period) = (0, 0);
                (get(device, &mut value, &mut period) == 0).then_some(value)
            };
            let temperature = self.temperature.and_then(|get| {
                let mut value = 0;
                // NVML_TEMPERATURE_GPU = 0.
                (get(device, 0, &mut value) == 0).then_some(f64::from(value))
            });
            Some(Sample {
                usage: rates.gpu,
                model: name,
                source: "NVIDIA",
                vram: self.vram(device),
                shared: None,
                temperature,
                memory_activity: Some(rates.memory),
                encode: self.encode.and_then(engine),
                decode: self.decode.and_then(engine),
            })
        }
    }

    fn vram(&self, device: Device) -> Option<(u64, u64)> {
        // SAFETY: device belongs to this live NVML session. Each function
        // receives its matching C struct. Prefer v2, which separates reserves.
        unsafe {
            let mut mem = MemoryV2 {
                version: size_of::<MemoryV2>() as u32 | (2 << 24),
                ..Default::default()
            };
            if let Some(get) = self.memory_v2
                && get(device, &mut mem) == 0
            {
                return Some((mem.used, mem.total));
            }
            let mut mem = Memory::default();
            (self.memory?(device, &mut mem) == 0).then_some((mem.used, mem.total))
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        // SAFETY: Nvml owns one successful call to nvmlInit_v2.
        unsafe {
            (self.shutdown)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_graphics_and_compute_records_count_once() {
        let mut device = HashMap::new();
        let entry = |pid, used_gpu_memory| ProcessInfo {
            pid,
            used_gpu_memory,
            ..Default::default()
        };
        merge_allocations(&mut device, &[entry(1, 400), entry(2, u64::MAX)]);
        merge_allocations(&mut device, &[entry(1, 380), entry(3, 0)]);
        assert_eq!(device, HashMap::from([(1, 400), (3, 0)]));
    }
}
