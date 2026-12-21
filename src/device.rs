use crate::gesture::{Action, Contact, Frame, Gestures};
use evdev::raw_stream::RawDevice;
use evdev::{
    AbsoluteAxisCode as Abs, BusType, EventSummary, InputEvent, KeyCode, PropType,
    SynchronizationCode as Syn,
};
use std::ffi::{c_int, c_ulong};
use std::fs::{self, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SYS_INPUT: &str = "/sys/class/input";
const DEV_INPUT: &str = "/dev/input";
const PREFERRED: [&str; 7] = ["asus", "asue", "asup", "ascp", "asce", "ascf", "elan"];
const KEYBOARD_KEYS: [KeyCode; 3] = [KeyCode::KEY_A, KeyCode::KEY_ENTER, KeyCode::KEY_SPACE];
const CLICK_BUTTONS: [KeyCode; 3] = [KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT, KeyCode::BTN_MIDDLE];
const MT_AXES: [Abs; 4] = [
    Abs::ABS_MT_SLOT,
    Abs::ABS_MT_POSITION_X,
    Abs::ABS_MT_POSITION_Y,
    Abs::ABS_MT_TRACKING_ID,
];
const MAX_SLOTS: usize = 256;

// Linux ABI on Fedora x86_64 and aarch64. std adds O_CLOEXEC to OpenOptions.
const O_NONBLOCK: c_int = 0o4000;
const O_NOFOLLOW: c_int = 0o400000;
const POLLIN: i16 = 0x01;
const POLLERR: i16 = 0x08;
const POLLHUP: i16 = 0x10;
const POLLNVAL: i16 = 0x20;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, count: c_ulong, timeout_ms: c_int) -> c_int;
}

pub struct Candidate {
    pub name: String,
    pub path: PathBuf,
    sys_path: PathBuf,
    preferred: bool,
}

pub fn candidates(device_name: Option<&str>) -> io::Result<Vec<Candidate>> {
    let filter = device_name.unwrap_or("Touchpad").trim().to_lowercase();
    let mut candidates = Vec::new();
    for path in fs::read_dir(SYS_INPUT)?.flatten().map(|entry| entry.path()) {
        let Some(node) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(index) = node.strip_prefix("event") else {
            continue;
        };
        if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(name) = fs::read_to_string(path.join("device/name")) else {
            continue;
        };
        let name = name.trim_end_matches('\n');
        let lower = name.to_lowercase();
        if !lower.contains(&filter) {
            continue;
        }
        let Ok(sys_path) = path.canonicalize() else {
            continue;
        };
        if !sys_path.starts_with("/sys/devices") || sys_path.starts_with("/sys/devices/virtual") {
            continue;
        }
        let Ok(abs) = fs::read_to_string(sys_path.join("device/capabilities/abs")) else {
            continue;
        };
        let Ok(keys) = fs::read_to_string(sys_path.join("device/capabilities/key")) else {
            continue;
        };
        if has_mt_axes(&abs) && !KEYBOARD_KEYS.iter().any(|key| bitmap_has(&keys, key.0)) {
            candidates.push(Candidate {
                name: name.into(),
                path: Path::new(DEV_INPUT).join(node),
                sys_path,
                preferred: PREFERRED.iter().any(|word| lower.contains(word)),
            });
        }
    }
    candidates.sort_by(|a, b| b.preferred.cmp(&a.preferred).then(a.path.cmp(&b.path)));
    Ok(candidates)
}

fn has_mt_axes(bitmap: &str) -> bool {
    MT_AXES.iter().all(|axis| bitmap_has(bitmap, axis.0))
}

fn bitmap_has(bitmap: &str, bit: u16) -> bool {
    let bit = u32::from(bit);
    bitmap
        .split_whitespace()
        .rev()
        .nth((bit / usize::BITS) as usize)
        .and_then(|word| usize::from_str_radix(word, 16).ok())
        .is_some_and(|word| word & (1 << (bit % usize::BITS)) != 0)
}

#[derive(Clone, Copy)]
struct Axis {
    min: i32,
    max: i32,
    resolution: f64,
}

impl Axis {
    fn mm(self, value: i32) -> f64 {
        (f64::from(value.clamp(self.min, self.max)) - f64::from(self.min)) / self.resolution
    }
}

#[derive(Clone, Copy)]
struct Slot {
    id: i32,
    x: i32,
    y: i32,
}

const EMPTY_SLOT: Slot = Slot {
    id: -1,
    x: 0,
    y: 0,
};

pub struct Touchpad {
    device: RawDevice,
    slots: Vec<Slot>,
    selected: Option<usize>,
    x: Axis,
    y: Axis,
    held_buttons: [bool; CLICK_BUTTONS.len()],
    clicked: bool,
    needs_sync: bool,
    contacts: Vec<Contact>,
}

impl Candidate {
    pub fn open(&self) -> io::Result<Touchpad> {
        let number = fs::read_to_string(self.sys_path.join("dev"))?;
        let metadata = fs::symlink_metadata(&self.path)?;
        if !same_device(&metadata, &number) {
            return Err(io::Error::other("el nodo no coincide con sysfs"));
        }

        // RawDevice::open tries O_RDWR first. from_fd only queries the given fd.
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK | O_NOFOLLOW)
            .open(&self.path)?;
        if !same_device(&file.metadata()?, &number)
            || self.path.file_name().is_none_or(|node| {
                fs::canonicalize(Path::new(SYS_INPUT).join(node))
                    .ok()
                    .as_ref()
                    != Some(&self.sys_path)
            })
        {
            return Err(io::Error::other("el nodo cambió durante la apertura"));
        }
        let device = RawDevice::from_fd(file.into())?;
        if device.name() != Some(self.name.as_str())
            || device.input_id().bus_type() == BusType::BUS_VIRTUAL
        {
            return Err(io::Error::other(
                "el nombre cambió o el dispositivo es virtual",
            ));
        }
        Touchpad::new(device)
    }
}

fn same_device(metadata: &fs::Metadata, number: &str) -> bool {
    let rdev = metadata.rdev();
    let major = ((rdev >> 8) & 0xfff) | ((rdev >> 32) & 0xffff_f000);
    let minor = (rdev & 0xff) | ((rdev >> 12) & 0xffff_ff00);
    metadata.file_type().is_char_device()
        && number.trim().split_once(':').is_some_and(|(a, b)| {
            a.parse::<u64>().ok() == Some(major) && b.parse::<u64>().ok() == Some(minor)
        })
}

impl Touchpad {
    fn new(device: RawDevice) -> io::Result<Self> {
        let props = device.properties();
        let finger = device
            .supported_keys()
            .is_some_and(|keys| keys.contains(KeyCode::BTN_TOOL_FINGER));
        if !props.contains(PropType::POINTER)
            || props.contains(PropType::DIRECT)
            || !(props.contains(PropType::BUTTONPAD) || finger)
        {
            return Err(io::Error::other("faltan las propiedades de touchpad"));
        }
        if !device
            .supported_absolute_axes()
            .is_some_and(|axes| MT_AXES.iter().all(|axis| axes.contains(*axis)))
        {
            return Err(io::Error::other("faltan ejes multitáctiles de tipo B"));
        }

        let abs = device.get_abs_state()?;
        let slot = &abs[Abs::ABS_MT_SLOT.0 as usize];
        let count = i64::from(slot.maximum) + 1;
        if slot.minimum != 0 || !(1..=MAX_SLOTS as i64).contains(&count) {
            return Err(io::Error::other("rango de slots no válido"));
        }
        let position = |code: Abs| {
            let axis = &abs[code.0 as usize];
            if axis.maximum <= axis.minimum || axis.resolution <= 0 {
                return Err(io::Error::other("rango o resolución de posición no válidos"));
            }
            Ok(Axis {
                min: axis.minimum,
                max: axis.maximum,
                resolution: f64::from(axis.resolution),
            })
        };
        let count = count as usize;
        Ok(Self {
            device,
            slots: vec![EMPTY_SLOT; count],
            selected: None,
            x: position(Abs::ABS_MT_POSITION_X)?,
            y: position(Abs::ABS_MT_POSITION_Y)?,
            held_buttons: [false; CLICK_BUTTONS.len()],
            clicked: false,
            needs_sync: true,
            contacts: Vec::with_capacity(count),
        })
    }

    pub fn dimensions_mm(&self) -> (f64, f64) {
        (self.x.mm(self.x.max), self.y.mm(self.y.max))
    }

    pub fn dispatch(&mut self, gestures: &mut Gestures) -> io::Result<Vec<Action>> {
        let mut actions = Vec::new();
        if self.needs_sync {
            self.resync(gestures)?;
            return Ok(actions);
        }
        if !ready(self.device.as_raw_fd())? {
            return Ok(actions);
        }
        for event in batch(&mut self.device)? {
            if matches!(
                event.destructure(),
                EventSummary::Synchronization(_, Syn::SYN_DROPPED, _)
            ) {
                gestures.sync_lost();
                self.needs_sync = true;
                actions.clear();
                break;
            }
            self.process(event, gestures, &mut actions);
        }
        Ok(actions)
    }

    fn resync(&mut self, gestures: &mut Gestures) -> io::Result<()> {
        gestures.sync_lost();
        // Discard queued packets surrounding the snapshot. If events arrived
        // during the queries, retry until the snapshot and queue agree.
        if !batch(&mut self.device)?.is_empty() {
            return Ok(());
        }
        let abs = self.device.get_abs_state()?;
        let keys = self.device.get_key_state()?;
        let fd = self.device.as_raw_fd();
        let ids = read_slots(fd, Abs::ABS_MT_TRACKING_ID, self.slots.len())?;
        let xs = read_slots(fd, Abs::ABS_MT_POSITION_X, self.slots.len())?;
        let ys = read_slots(fd, Abs::ABS_MT_POSITION_Y, self.slots.len())?;
        if !batch(&mut self.device)?.is_empty() {
            return Ok(());
        }
        for (index, slot) in self.slots.iter_mut().enumerate() {
            *slot = Slot {
                id: ids[index + 1],
                x: xs[index + 1],
                y: ys[index + 1],
            };
        }
        self.select_slot(abs[Abs::ABS_MT_SLOT.0 as usize].value);
        self.held_buttons = CLICK_BUTTONS.map(|key| keys.contains(key));
        self.clicked = false;
        self.needs_sync = false;
        // The snapshot can clear the block if all fingers are already up.
        self.report(0, gestures, &mut Vec::new());
        Ok(())
    }

    fn select_slot(&mut self, value: i32) {
        self.selected = usize::try_from(value)
            .ok()
            .filter(|&index| index < self.slots.len());
    }

    fn process(&mut self, event: InputEvent, gestures: &mut Gestures, actions: &mut Vec<Action>) {
        match event.destructure() {
            EventSummary::AbsoluteAxis(_, Abs::ABS_MT_SLOT, value) => self.select_slot(value),
            EventSummary::AbsoluteAxis(_, axis, value) => {
                if let Some(index) = self.selected {
                    let slot = &mut self.slots[index];
                    match axis {
                        Abs::ABS_MT_TRACKING_ID => slot.id = value,
                        Abs::ABS_MT_POSITION_X => slot.x = value,
                        Abs::ABS_MT_POSITION_Y => slot.y = value,
                        _ => {}
                    }
                }
            }
            EventSummary::Key(_, key, value) => {
                if let Some(index) = CLICK_BUTTONS.iter().position(|&button| button == key) {
                    self.held_buttons[index] = value != 0;
                    self.clicked |= value != 0;
                }
            }
            EventSummary::Synchronization(_, Syn::SYN_REPORT, _) => {
                let time = event
                    .timestamp()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                self.report(time.as_millis() as u64, gestures, actions);
            }
            _ => {}
        }
    }

    fn report(&mut self, timestamp_ms: u64, gestures: &mut Gestures, actions: &mut Vec<Action>) {
        self.contacts.clear();
        self.contacts.extend(
            self.slots
                .iter()
                .enumerate()
                .filter(|(_, state)| state.id >= 0)
                .map(|(slot, state)| Contact {
                    slot,
                    tracking_id: state.id,
                    x: self.x.mm(state.x),
                    y: self.y.mm(state.y),
                }),
        );
        actions.extend(gestures.update(Frame {
            timestamp_ms,
            contacts: &self.contacts,
            button_pressed: self.clicked || self.held_buttons.contains(&true),
        }));
        self.clicked = false;
    }
}

fn ready(fd: RawFd) -> io::Result<bool> {
    let mut descriptor = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    // SAFETY: poll receives one initialized pollfd for the duration of the call.
    let result = unsafe { poll(&mut descriptor, 1, 250) };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    if descriptor.revents & (POLLERR | POLLHUP | POLLNVAL) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "dispositivo desconectado",
        ));
    }
    Ok(descriptor.revents & POLLIN != 0)
}

fn batch(device: &mut RawDevice) -> io::Result<Vec<InputEvent>> {
    match device.fetch_events() {
        Ok(events) => {
            let events: Vec<_> = events.collect();
            if events.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "fin del dispositivo",
                ));
            }
            Ok(events)
        }
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn read_slots(fd: RawFd, axis: Abs, count: usize) -> io::Result<Vec<i32>> {
    // EVIOCGMTSLOTS(len) from linux/input.h, with asm-generic ioctl encoding.
    let mut values = vec![0i32; count + 1];
    values[0] = i32::from(axis.0);
    let bytes = size_of_val(values.as_slice()) as c_ulong;
    let request = (2 << 30) | (bytes << 16) | (c_ulong::from(b'E') << 8) | 0x0a;
    // SAFETY: the size in the ioctl matches the initialized, writable buffer.
    if unsafe { ioctl(fd, request, values.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sysfs_bitmap_requires_every_type_b_axis() {
        let bitmap = MT_AXES.iter().fold(0usize, |mask, axis| mask | (1 << axis.0));
        assert!(has_mt_axes(&format!("{bitmap:x}")));
        for axis in MT_AXES {
            assert!(!has_mt_axes(&format!("{:x}", bitmap & !(1 << axis.0))));
        }
        assert!(!has_mt_axes("invalid"));
    }

    #[test]
    fn converts_axis_relative_to_minimum() {
        let axis = Axis {
            min: 100,
            max: 1590,
            resolution: 10.0,
        };
        assert_eq!(axis.mm(1590), 149.0);
        assert_eq!(axis.mm(95), 0.0);
    }
}
