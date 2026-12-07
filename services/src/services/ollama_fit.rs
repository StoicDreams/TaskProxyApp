//! Whether a model fits this computer: its memory (sysinfo) and its graphics memory, read for each kind of graphics
//! card in its own way, since no one way covers them all: NVIDIA's `nvidia-smi`, AMD's driver files on Linux, Apple
//! Silicon's unified memory, and DXGI's adapter list on Windows.

use crate::prelude::*;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Graphics memory under this is an integrated chip's share, which Ollama doesn't run models on.
const LEAST_GRAPHICS: u64 = 2 * 1024 * 1024 * 1024;
/// What the system and other programs keep of the memory when a model runs on the CPU.
const KEPT_FOR_SYSTEM: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum GpuKind {
    Nvidia,
    Amd,
    /// Apple Silicon: the graphics share the computer's memory.
    Apple,
    /// Any other, as Windows lists it.
    Other,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Gpu {
    pub name: String,
    /// Its memory in bytes; for Apple Silicon, the part of the computer's memory its graphics may use.
    pub memory: u64,
    pub kind: GpuKind,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Computer {
    /// The computer's memory in bytes.
    pub memory: u64,
    pub gpus: Vec<Gpu>,
}

/// How well a model fits: on the graphics card, on the CPU, or not at all.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Fit {
    /// `gpu`, `cpu` or `none`.
    pub level: String,
    pub text: String,
}

/// Bytes as whole gigabytes, as a card's memory is named: 12 GB.
pub(crate) fn whole_gb(bytes: u64) -> String {
    format!("{} GB", (bytes as f64 / GIB).round().max(1.0) as u64)
}

/// The memory a model needs to run: its file, a tenth more for its working memory, and half a gigabyte for its
/// context.
pub(crate) fn needed(size: u64) -> u64 {
    size + size / 10 + 512 * 1024 * 1024
}

/// The graphics memory a model can use: the cards of the kind with the most of it together, as Ollama splits a model
/// across cards of one kind, leaving out integrated chips. With it, whether it's Apple Silicon's unified memory.
pub(crate) fn graphics_memory(computer: &Computer) -> Option<(u64, GpuKind)> {
    let mut by_kind: Vec<(u64, GpuKind)> = Vec::new();
    for gpu in computer.gpus.iter().filter(|gpu| gpu.memory >= LEAST_GRAPHICS || gpu.kind == GpuKind::Apple) {
        match by_kind.iter_mut().find(|(_, kind)| *kind == gpu.kind) {
            Some((memory, _)) => *memory += gpu.memory,
            None => by_kind.push((gpu.memory, gpu.kind)),
        }
    }
    by_kind.into_iter().max_by_key(|(memory, _)| *memory)
}

/// Whether a model of `size` bytes fits the computer, said as the catalog shows it.
pub(crate) fn fit(size: u64, computer: &Computer) -> Fit {
    let need = needed(size);
    let graphics = graphics_memory(computer);
    if let Some((memory, kind)) = graphics
        && need <= memory
    {
        let text = if kind == GpuKind::Apple {
            format!("Fits in your {} of unified memory", whole_gb(computer.memory))
        } else {
            format!("Fits in your {} of graphics memory", whole_gb(memory))
        };
        return Fit { level: String::from("gpu"), text };
    }
    if computer.memory > 0 && need + KEPT_FOR_SYSTEM <= computer.memory {
        let text = match graphics {
            Some((_, GpuKind::Apple)) => String::from("Too large for the graphics' share of your memory: will run on the CPU, slowly"),
            Some((memory, _)) => format!("Too large for your {} of graphics memory: will run on the CPU, slowly", whole_gb(memory)),
            None => String::from("Will run on the CPU, slowly"),
        };
        return Fit { level: String::from("cpu"), text };
    }
    Fit { level: String::from("none"), text: format!("Too large for this computer's {} of memory", whole_gb(computer.memory)) }
}

/// The part of Apple Silicon's memory its graphics may use: macOS lets them have about two thirds of up to 36 GB, and
/// three quarters of more.
pub(crate) fn apple_graphics_share(memory: u64) -> u64 {
    if memory as f64 <= 36.0 * GIB { memory / 3 * 2 } else { memory / 4 * 3 }
}

/// NVIDIA's cards from `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`: a line a card, its
/// name and its memory in MiB.
pub(crate) fn parse_nvidia_smi(text: &str) -> Vec<Gpu> {
    text.lines()
        .filter_map(|line| {
            let (name, mib) = line.trim().rsplit_once(',')?;
            let mib: u64 = mib.trim().parse().ok()?;
            Some(Gpu { name: name.trim().to_string(), memory: mib * 1024 * 1024, kind: GpuKind::Nvidia })
        })
        .collect()
}

/// AMD's cards on Linux, from the amdgpu driver's files under `drm` (`/sys/class/drm`): each `card<N>` whose
/// `device/vendor` is AMD's (0x1002), with `device/mem_info_vram_total` in bytes.
pub(crate) fn read_amd_sysfs(drm: &Path) -> Vec<Gpu> {
    let Ok(entries) = fs::read_dir(drm) else { return Vec::new() };
    let mut cards: Vec<(String, Gpu)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // (card1-DP-1 and the like are a card's connectors)
            if !name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
                return None;
            }
            let device = entry.path().join("device");
            if fs::read_to_string(device.join("vendor")).ok()?.trim() != "0x1002" {
                return None;
            }
            let memory: u64 = fs::read_to_string(device.join("mem_info_vram_total")).ok()?.trim().parse().ok()?;
            let product = fs::read_to_string(device.join("product_name")).ok().map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
            Some((name, Gpu { name: product.unwrap_or_else(|| String::from("AMD graphics")), memory, kind: GpuKind::Amd }))
        })
        .collect();
    cards.sort_by(|a, b| a.0.cmp(&b.0));
    cards.into_iter().map(|(_, gpu)| gpu).collect()
}

/// NVIDIA's cards, when its driver's `nvidia-smi` is installed.
pub(crate) fn read_nvidia(os: &dyn crate::os::Os) -> Vec<Gpu> {
    let paths = [String::from("/usr/bin/nvidia-smi"), String::from("C:/Windows/System32/nvidia-smi.exe")];
    let Some(program) = super::languages::find_program(os, "nvidia-smi", &paths) else { return Vec::new() };
    let args = ["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"].map(String::from);
    super::languages::run_check(os, &program, &args, "nvidia-smi").map(|out| parse_nvidia_smi(&out)).unwrap_or_default()
}

/// The computer's memory and graphics cards, read now (`Os::hardware` on this computer).
pub(crate) fn read_hardware(os: &dyn crate::os::Os) -> crate::os::Hardware {
    let computer = read_computer(os);
    crate::os::Hardware {
        memory: computer.memory,
        graphics: computer
            .gpus
            .into_iter()
            .map(|gpu| crate::os::Graphics {
                name: gpu.name,
                memory: gpu.memory,
                kind: match gpu.kind {
                    GpuKind::Nvidia => "nvidia",
                    GpuKind::Amd => "amd",
                    GpuKind::Apple => "apple",
                    GpuKind::Other => "other",
                }
                .to_string(),
            })
            .collect(),
    }
}

impl From<crate::os::Hardware> for Computer {
    fn from(hardware: crate::os::Hardware) -> Self {
        Computer {
            memory: hardware.memory,
            gpus: hardware
                .graphics
                .into_iter()
                .map(|card| Gpu {
                    name: card.name,
                    memory: card.memory,
                    kind: match card.kind.as_str() {
                        "nvidia" => GpuKind::Nvidia,
                        "amd" => GpuKind::Amd,
                        "apple" => GpuKind::Apple,
                        _ => GpuKind::Other,
                    },
                })
                .collect(),
        }
    }
}

/// The computer's memory and graphics cards, read now.
fn read_computer(os: &dyn crate::os::Os) -> Computer {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let system = System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()));
    let memory = system.map(|system| system.total_memory()).unwrap_or_default();
    let mut gpus = Vec::new();
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        gpus.push(Gpu { name: String::from("Apple Silicon"), memory: apple_graphics_share(memory), kind: GpuKind::Apple });
    }
    #[cfg(windows)]
    gpus.extend(dxgi::adapters());
    if cfg!(target_os = "linux") {
        gpus.extend(read_nvidia(os));
        gpus.extend(read_amd_sysfs(Path::new("/sys/class/drm")));
    }
    Computer { memory, gpus }
}

/// The graphics adapters DXGI lists on Windows, with their own memory: every kind of card, by its driver. COM's
/// interfaces declared here, as windows-sys has only their functions.
#[cfg(windows)]
mod dxgi {
    use super::{Gpu, GpuKind};
    use std::ffi::c_void;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    /// IDXGIFactory1's id.
    const IID_IDXGI_FACTORY1: Guid = Guid(0x770a_ae78, 0xf26f, 0x4dba, [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87]);
    const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002_u32 as i32;
    const SOFTWARE: u32 = 2;

    #[repr(C)]
    struct AdapterDesc1 {
        description: [u16; 128],
        vendor_id: u32,
        device_id: u32,
        sub_sys_id: u32,
        revision: u32,
        dedicated_video_memory: usize,
        dedicated_system_memory: usize,
        shared_system_memory: usize,
        luid: (u32, i32),
        flags: u32,
    }

    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
    type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut AdapterDesc1) -> i32;

    #[link(name = "dxgi")]
    unsafe extern "system" {
        fn CreateDXGIFactory1(riid: *const Guid, factory: *mut *mut c_void) -> i32;
    }

    /// The `at`th function of a COM object's table.
    unsafe fn method(object: *mut c_void, at: usize) -> *const c_void {
        // SAFETY: a COM object starts with a pointer to its table of functions, which has at least `at + 1`.
        unsafe { *(*(object as *const *const *const c_void)).add(at) }
    }

    pub(super) fn adapters() -> Vec<Gpu> {
        let mut found = Vec::new();
        let mut factory: *mut c_void = std::ptr::null_mut();
        // SAFETY: the factory is asked for by its id and released once done; each adapter is released after its
        // description is read. Slots: IUnknown 0-2, IDXGIObject 3-6, IDXGIFactory 7-11, EnumAdapters1 12;
        // IDXGIAdapter 7-9, GetDesc1 10.
        unsafe {
            if CreateDXGIFactory1(&IID_IDXGI_FACTORY1, &mut factory) < 0 || factory.is_null() {
                return found;
            }
            let enum_adapters: EnumAdapters1 = std::mem::transmute(method(factory, 12));
            for at in 0..16 {
                let mut adapter: *mut c_void = std::ptr::null_mut();
                let result = enum_adapters(factory, at, &mut adapter);
                if result == DXGI_ERROR_NOT_FOUND || result < 0 || adapter.is_null() {
                    break;
                }
                let get_desc: GetDesc1 = std::mem::transmute(method(adapter, 10));
                let mut desc: AdapterDesc1 = std::mem::zeroed();
                if get_desc(adapter, &mut desc) >= 0 && desc.flags & SOFTWARE == 0 {
                    let end = desc.description.iter().position(|c| *c == 0).unwrap_or(desc.description.len());
                    let kind = match desc.vendor_id {
                        0x10de => GpuKind::Nvidia,
                        0x1002 => GpuKind::Amd,
                        _ => GpuKind::Other,
                    };
                    found.push(Gpu { name: String::from_utf16_lossy(&desc.description[..end]), memory: desc.dedicated_video_memory as u64, kind });
                }
                let release: Release = std::mem::transmute(method(adapter, 2));
                release(adapter);
            }
            let release: Release = std::mem::transmute(method(factory, 2));
            release(factory);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn gpu(memory: u64, kind: GpuKind) -> Gpu {
        Gpu { name: String::from("Card"), memory, kind }
    }

    #[test]
    fn a_model_fits_the_graphics_card_the_cpu_or_nothing() {
        let computer = Computer { memory: 32 * GB, gpus: vec![gpu(12 * GB, GpuKind::Nvidia)] };
        assert_eq!(fit(4_683_000_000, &computer), Fit { level: "gpu".into(), text: "Fits in your 12 GB of graphics memory".into() });
        let cpu = fit(17_396_000_000, &computer);
        assert_eq!((cpu.level.as_str(), cpu.text.as_str()), ("cpu", "Too large for your 12 GB of graphics memory: will run on the CPU, slowly"));
        assert_eq!(fit(40 * GB, &computer).text, "Too large for this computer's 32 GB of memory");
        let no_card = Computer { memory: 16 * GB, gpus: vec![] };
        assert_eq!(fit(4_683_000_000, &no_card).text, "Will run on the CPU, slowly");
    }

    #[test]
    fn integrated_chips_are_left_out_and_cards_of_one_kind_add_up() {
        let computer = Computer { memory: 64 * GB, gpus: vec![gpu(GB / 2, GpuKind::Amd), gpu(8 * GB, GpuKind::Nvidia), gpu(8 * GB, GpuKind::Nvidia)] };
        assert_eq!(graphics_memory(&computer), Some((16 * GB, GpuKind::Nvidia)));
        let only_chip = Computer { memory: 64 * GB, gpus: vec![gpu(GB / 2, GpuKind::Amd)] };
        assert_eq!(graphics_memory(&only_chip), None);
    }

    #[test]
    fn apple_silicon_fits_in_the_graphics_share_of_its_unified_memory() {
        let memory = 16 * GB;
        let computer = Computer { memory, gpus: vec![gpu(apple_graphics_share(memory), GpuKind::Apple)] };
        assert_eq!(fit(4_683_000_000, &computer).text, "Fits in your 16 GB of unified memory");
        // (More than two thirds of 16 GB, less than all of it)
        assert_eq!(fit(11_000_000_000, &computer).level, "cpu");
        assert_eq!(apple_graphics_share(64 * GB), 48 * GB);
    }

    #[test]
    fn nvidia_smis_cards_are_read_with_their_memory() {
        let cards = parse_nvidia_smi("NVIDIA GeForce RTX 3060, 12288\nNVIDIA RTX A4000, 16376\n\nnot a card\n");
        assert_eq!(cards.len(), 2);
        assert_eq!((cards[0].name.as_str(), cards[0].memory), ("NVIDIA GeForce RTX 3060", 12 * GB));
        assert_eq!(whole_gb(cards[1].memory), "16 GB");
    }

    #[test]
    fn amd_cards_are_read_from_the_drivers_files_and_others_left_out() {
        let drm = tempfile::tempdir().unwrap();
        let card = |name: &str, vendor: &str, vram: Option<&str>, product: Option<&str>| {
            let device = drm.path().join(name).join("device");
            fs::create_dir_all(&device).unwrap();
            fs::write(device.join("vendor"), vendor).unwrap();
            if let Some(vram) = vram {
                fs::write(device.join("mem_info_vram_total"), vram).unwrap();
            }
            if let Some(product) = product {
                fs::write(device.join("product_name"), product).unwrap();
            }
        };
        card("card1", "0x1002\n", Some("12868124672\n"), None);
        card("card2", "0x1002\n", Some("17163091968\n"), Some("Radeon RX 7800 XT\n"));
        card("card1-DP-1", "0x1002\n", Some("1"), None);
        card("card3", "0x10de\n", Some("1"), None);
        card("card4", "0x1002\n", None, None);
        let found = read_amd_sysfs(drm.path());
        assert_eq!(found.iter().map(|g| (g.name.as_str(), g.memory)).collect::<Vec<_>>(), [("AMD graphics", 12_868_124_672), ("Radeon RX 7800 XT", 17_163_091_968)]);
        assert!(read_amd_sysfs(&drm.path().join("missing")).is_empty());
    }
}
