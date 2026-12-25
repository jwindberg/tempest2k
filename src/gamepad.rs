//! Zero-dependency cross-platform USB joystick, gamepad, and arcade button driver.
//!
//! Supports:
//! - Standard USB gamepads (retro 2-axis 10-button pads like `SWITCH CO.,LTD. USB Gamepad`
//!   `0079:0011` / Retro-Bit Sega/SNES, as well as modern dual-stick Xbox / PlayStation /
//!   Switch Pro controllers with D-pad + analog sticks)
//! - **FightBox R5 USB Arcade Spinner Controller** (Arduino Pro Micro exposing a USB mouse for
//!   the Omron optical encoder + a 10-button USB joystick for the Sanwa OBSF-24/30 push buttons)
//! - **Linux**: non-blocking `/dev/input/js0..js7` kernel joystick interface (`js_event`)
//! - **Windows**: `winmm.dll` `joyGetPosEx` multimedia joystick API (`JOYSTICKID1..16`)
//! - **macOS**: `IOKit` `IOHIDManager` USB HID joystick/gamepad polling

/// Detected controller button layout for default action mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PadLayout {
    /// FightBox R5 / Arduino Pro Micro arcade spinner button box (0 axes).
    #[default]
    ArcadeSpinner,
    /// 2-axis, <=10-button retro USB gamepad (e.g. `SWITCH CO.,LTD. USB Gamepad` `0079:0011`).
    Retro10Btn,
    /// Modern dual-stick USB gamepad (Xbox / PlayStation / Switch Pro).
    Modern,
}

/// One button transition reported by a connected USB joystick / arcade controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GamepadButtonEvent {
    pub button: u8, // 0-based button index (0..31)
    pub pressed: bool,
}

/// Directional (D-pad / analog stick) snapshot and active controller layout for the current frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GamepadAxes {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub menu_left: bool,
    pub menu_right: bool,
    pub menu_up: bool,
    pub menu_down: bool,
    pub layout: PadLayout,
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{GamepadAxes, GamepadButtonEvent, PadLayout};
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    const O_NONBLOCK: i32 = 0x800;
    const JS_EVENT_BUTTON: u8 = 0x01;
    const JS_EVENT_AXIS: u8 = 0x02;
    const JS_EVENT_INIT: u8 = 0x80;
    const DIR_THRESH: f32 = 0.35;
    const MENU_THRESH: f32 = 0.55;

    // Linux ioctl `JSIOCGNAME(len)`: _IOC(_IOC_READ, 'j', 0x13, len)
    // For len = 128 (0x80): (2 << 30) | (128 << 16) | (b'j' << 8) | 0x13 = 0x80806A13
    const JSIOCGNAME_128: u64 = 0x8080_6A13;

    unsafe extern "C" {
        fn ioctl(fd: i32, request: u64, ...) -> i32;
    }

    struct JsDevice {
        index: usize,
        file: File,
        name: String,
        is_spinner_name: bool,
        axes: [f32; 16],
        max_axis_seen: usize,
        max_btn_seen: usize,
        buttons_held: u32,
    }

    impl JsDevice {
        fn layout(&self) -> PadLayout {
            if self.is_spinner_name || self.max_axis_seen == 0 {
                PadLayout::ArcadeSpinner
            } else if self.max_axis_seen <= 2 && self.max_btn_seen <= 10 {
                PadLayout::Retro10Btn
            } else {
                PadLayout::Modern
            }
        }
    }

    pub struct GamepadPoller {
        devices: Vec<JsDevice>,
        buttons_held: u32,
        axes_state: GamepadAxes,
        active_layout: PadLayout,
        prev_dir: (i8, i8),
        repeat_timer: u32,
        rescan_counter: u32,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let mut p = Self {
                devices: Vec::new(),
                buttons_held: 0,
                axes_state: GamepadAxes::default(),
                active_layout: PadLayout::ArcadeSpinner,
                prev_dir: (0, 0),
                repeat_timer: 0,
                rescan_counter: 0,
            };
            p.scan();
            let _ = p.poll();
            p
        }

        fn scan(&mut self) {
            for idx in 0..8usize {
                if self.devices.iter().any(|d| d.index == idx) {
                    continue;
                }
                let path = format!("/dev/input/js{idx}");
                let Ok(file) = OpenOptions::new()
                    .read(true)
                    .custom_flags(O_NONBLOCK)
                    .open(&path)
                else {
                    continue;
                };
                let mut name_buf = [0u8; 128];
                let name = unsafe {
                    let rc = ioctl(file.as_raw_fd(), JSIOCGNAME_128, name_buf.as_mut_ptr());
                    if rc > 0 {
                        let end = name_buf.iter().position(|&b| b == 0).unwrap_or(name_buf.len());
                        String::from_utf8_lossy(&name_buf[..end]).trim().to_string()
                    } else {
                        format!("USB JOYSTICK {idx}")
                    }
                };
                let upper = name.to_ascii_uppercase();
                let is_spinner_name = upper.contains("ARDUINO")
                    || upper.contains("FIGHTBOX")
                    || upper.contains("SPINNER");
                self.devices.push(JsDevice {
                    index: idx,
                    file,
                    name,
                    is_spinner_name,
                    axes: [0.0; 16],
                    max_axis_seen: 0,
                    max_btn_seen: 0,
                    buttons_held: 0,
                });
            }
        }

        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            self.rescan_counter = self.rescan_counter.wrapping_add(1);
            // Hot-plug scan every ~3 seconds so plugging in a gamepad or spinner works anytime
            if self.rescan_counter % 180 == 0 {
                self.scan();
            }

            let mut events = Vec::new();
            let mut buf = [0u8; 8];
            let mut disconnected = Vec::new();
            let mut event_layout: Option<PadLayout> = None;

            for (di, dev) in self.devices.iter_mut().enumerate() {
                loop {
                    match dev.file.read(&mut buf) {
                        Ok(8) => {
                            let value = i16::from_le_bytes([buf[4], buf[5]]);
                            let kind = buf[6];
                            let is_init = (kind & JS_EVENT_INIT) != 0;
                            let ev_type = kind & !JS_EVENT_INIT;
                            let number = buf[7] as usize;
                            match ev_type {
                                JS_EVENT_BUTTON if number < 32 => {
                                    if number + 1 > dev.max_btn_seen {
                                        dev.max_btn_seen = number + 1;
                                    }
                                    let pressed = value != 0;
                                    let bit = 1u32 << number;
                                    if pressed {
                                        dev.buttons_held |= bit;
                                    } else {
                                        dev.buttons_held &= !bit;
                                    }
                                    if !is_init {
                                        if pressed {
                                            event_layout = Some(dev.layout());
                                        }
                                        events.push(GamepadButtonEvent {
                                            button: number as u8,
                                            pressed,
                                        });
                                    }
                                }
                                JS_EVENT_AXIS if number < dev.axes.len() => {
                                    if number + 1 > dev.max_axis_seen {
                                        dev.max_axis_seen = number + 1;
                                    }
                                    let norm = (value as f32 / 32767.0).clamp(-1.0, 1.0);
                                    dev.axes[number] = norm;
                                    if !is_init && norm.abs() > DIR_THRESH {
                                        event_layout = Some(dev.layout());
                                    }
                                }
                                _ => {}
                            }
                        }
                        Ok(_) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => {
                            disconnected.push(di);
                            break;
                        }
                    }
                }
            }

            for &di in disconnected.iter().rev() {
                self.devices.remove(di);
            }

            let mut combined_mask = 0u32;
            let mut mx = 0.0f32;
            let mut my = 0.0f32;
            for dev in &self.devices {
                combined_mask |= dev.buttons_held;
                if dev.max_axis_seen > 0 {
                    let mut dx = dev.axes[0];
                    let mut dy = dev.axes[1];
                    if dev.max_axis_seen >= 8 {
                        if dev.axes[6].abs() > dx.abs() {
                            dx = dev.axes[6];
                        }
                        if dev.axes[7].abs() > dy.abs() {
                            dy = dev.axes[7];
                        }
                    }
                    if dx.abs() > mx.abs() {
                        mx = dx;
                    }
                    if dy.abs() > my.abs() {
                        my = dy;
                    }
                }
            }
            self.buttons_held = combined_mask;

            if let Some(lay) = event_layout {
                self.active_layout = lay;
            } else if self.devices.is_empty() {
                self.active_layout = PadLayout::ArcadeSpinner;
            } else if !self.devices.iter().any(|d| d.layout() == self.active_layout) {
                self.active_layout = self.devices[0].layout();
            }

            let dir_x: i8 = if mx < -MENU_THRESH {
                -1
            } else if mx > MENU_THRESH {
                1
            } else {
                0
            };
            let dir_y: i8 = if my < -MENU_THRESH {
                -1
            } else if my > MENU_THRESH {
                1
            } else {
                0
            };
            let cur_dir = (dir_x, dir_y);

            let mut menu_left = false;
            let mut menu_right = false;
            let mut menu_up = false;
            let mut menu_down = false;

            if cur_dir != self.prev_dir {
                menu_left = dir_x < 0;
                menu_right = dir_x > 0;
                menu_up = dir_y < 0;
                menu_down = dir_y > 0;
                self.repeat_timer = 18;
            } else if cur_dir != (0, 0) {
                if self.repeat_timer == 0 {
                    menu_left = dir_x < 0;
                    menu_right = dir_x > 0;
                    menu_up = dir_y < 0;
                    menu_down = dir_y > 0;
                    self.repeat_timer = 6;
                } else {
                    self.repeat_timer -= 1;
                }
            } else {
                self.repeat_timer = 0;
            }
            self.prev_dir = cur_dir;

            self.axes_state = GamepadAxes {
                left: mx < -DIR_THRESH,
                right: mx > DIR_THRESH,
                up: my < -DIR_THRESH,
                down: my > DIR_THRESH,
                menu_left,
                menu_right,
                menu_up,
                menu_down,
                layout: self.active_layout,
            };

            events
        }

        pub fn axes(&self) -> GamepadAxes {
            self.axes_state
        }

        pub fn is_connected(&self) -> bool {
            !self.devices.is_empty()
        }

        pub fn device_name(&self) -> Option<&str> {
            // Prefer Arduino / FightBox / Spinner device name if multiple joysticks exist
            self.devices
                .iter()
                .find(|d| d.is_spinner_name)
                .or_else(|| self.devices.first())
                .map(|d| d.name.as_str())
        }

        pub fn held_mask(&self) -> u32 {
            self.buttons_held
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{GamepadAxes, GamepadButtonEvent, PadLayout};

    #[repr(C)]
    struct JoyInfoEx {
        dw_size: u32,
        dw_flags: u32,
        dw_xpos: u32,
        dw_ypos: u32,
        dw_zpos: u32,
        dw_rpos: u32,
        dw_upos: u32,
        dw_vpos: u32,
        dw_buttons: u32,
        dw_button_number: u32,
        dw_pov: u32,
        dw_reserved1: u32,
        dw_reserved2: u32,
    }

    const JOY_RETURNALL: u32 = 0x0000_00FF;
    const DIR_THRESH: f32 = 0.35;
    const MENU_THRESH: f32 = 0.55;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn joyGetPosEx(u_joy_id: u32, pji: *mut JoyInfoEx) -> u32;
    }

    pub struct GamepadPoller {
        prev_mask: u32,
        connected: bool,
        axes_state: GamepadAxes,
        prev_dir: (i8, i8),
        repeat_timer: u32,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let mut p = Self {
                prev_mask: 0,
                connected: false,
                axes_state: GamepadAxes::default(),
                prev_dir: (0, 0),
                repeat_timer: 0,
            };
            let _ = p.poll();
            p
        }

        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            let mut mask = 0u32;
            let mut any_ok = false;
            let mut mx = 0.0f32;
            let mut my = 0.0f32;
            for joy_id in 0..16u32 {
                let mut info = JoyInfoEx {
                    dw_size: std::mem::size_of::<JoyInfoEx>() as u32,
                    dw_flags: JOY_RETURNALL,
                    dw_xpos: 32768,
                    dw_ypos: 32768,
                    dw_zpos: 32768,
                    dw_rpos: 32768,
                    dw_upos: 32768,
                    dw_vpos: 32768,
                    dw_buttons: 0,
                    dw_button_number: 0,
                    dw_pov: 0xFFFF,
                    dw_reserved1: 0,
                    dw_reserved2: 0,
                };
                let rc = unsafe { joyGetPosEx(joy_id, &mut info) };
                if rc == 0 {
                    any_ok = true;
                    mask |= info.dw_buttons;
                    let mut dx = ((info.dw_xpos as f32) - 32767.5) / 32767.5;
                    let mut dy = ((info.dw_ypos as f32) - 32767.5) / 32767.5;
                    if info.dw_pov < 36000 {
                        let deg = info.dw_pov;
                        if (4500..=13500).contains(&deg) {
                            dx = 1.0;
                        } else if (22500..=31500).contains(&deg) {
                            dx = -1.0;
                        }
                        if deg <= 4500 || deg >= 31500 {
                            dy = -1.0;
                        } else if (13500..=22500).contains(&deg) {
                            dy = 1.0;
                        }
                    }
                    if dx.abs() > mx.abs() {
                        mx = dx;
                    }
                    if dy.abs() > my.abs() {
                        my = dy;
                    }
                }
            }
            self.connected = any_ok;

            let dir_x: i8 = if mx < -MENU_THRESH {
                -1
            } else if mx > MENU_THRESH {
                1
            } else {
                0
            };
            let dir_y: i8 = if my < -MENU_THRESH {
                -1
            } else if my > MENU_THRESH {
                1
            } else {
                0
            };
            let cur_dir = (dir_x, dir_y);
            let (mut ml, mut mr, mut mu, mut md) = (false, false, false, false);
            if cur_dir != self.prev_dir {
                ml = dir_x < 0;
                mr = dir_x > 0;
                mu = dir_y < 0;
                md = dir_y > 0;
                self.repeat_timer = 18;
            } else if cur_dir != (0, 0) {
                if self.repeat_timer == 0 {
                    ml = dir_x < 0;
                    mr = dir_x > 0;
                    mu = dir_y < 0;
                    md = dir_y > 0;
                    self.repeat_timer = 6;
                } else {
                    self.repeat_timer -= 1;
                }
            } else {
                self.repeat_timer = 0;
            }
            self.prev_dir = cur_dir;

            self.axes_state = GamepadAxes {
                left: mx < -DIR_THRESH,
                right: mx > DIR_THRESH,
                up: my < -DIR_THRESH,
                down: my > DIR_THRESH,
                menu_left: ml,
                menu_right: mr,
                menu_up: mu,
                menu_down: md,
                layout: if mx.abs() > DIR_THRESH || my.abs() > DIR_THRESH {
                    PadLayout::Modern
                } else {
                    self.axes_state.layout
                },
            };

            let mut events = Vec::new();
            let diff = mask ^ self.prev_mask;
            if diff != 0 {
                for b in 0..32u8 {
                    let bit = 1u32 << b;
                    if (diff & bit) != 0 {
                        events.push(GamepadButtonEvent {
                            button: b,
                            pressed: (mask & bit) != 0,
                        });
                    }
                }
                self.prev_mask = mask;
            }
            events
        }

        pub fn axes(&self) -> GamepadAxes {
            self.axes_state
        }

        pub fn is_connected(&self) -> bool {
            self.connected
        }

        pub fn device_name(&self) -> Option<&str> {
            if self.connected {
                Some("USB ARCADE CONTROLLER")
            } else {
                None
            }
        }

        pub fn held_mask(&self) -> u32 {
            self.prev_mask
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::GamepadButtonEvent;
    use std::ffi::{c_char, c_void};
    use std::ptr;

    #[repr(C)]
    struct CFCallBacksOpaque {
        _private: [u8; 0],
    }

    type CFAllocatorRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFMutableDictionaryRef = *mut c_void;
    type CFArrayRef = *const c_void;
    type CFSetRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFNumberRef = *const c_void;
    type IOHIDManagerRef = *mut c_void;
    type IOHIDDeviceRef = *mut c_void;
    type IOHIDElementRef = *mut c_void;
    type IOHIDValueRef = *mut c_void;

    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const K_HID_PAGE_GENERIC_DESKTOP: i32 = 0x01;
    const K_HID_USAGE_GD_JOYSTICK: i32 = 0x04;
    const K_HID_USAGE_GD_GAMEPAD: i32 = 0x05;
    const K_HID_PAGE_BUTTON: u32 = 0x09;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFAllocatorDefault: CFAllocatorRef;
        static kCFTypeDictionaryKeyCallBacks: CFCallBacksOpaque;
        static kCFTypeDictionaryValueCallBacks: CFCallBacksOpaque;
        static kCFTypeArrayCallBacks: CFCallBacksOpaque;
        fn CFRelease(cf: *const c_void);
        fn CFSetGetCount(the_set: CFSetRef) -> isize;
        fn CFSetGetValues(the_set: CFSetRef, values: *mut *const c_void);
        fn CFArrayGetCount(the_array: CFArrayRef) -> isize;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: isize) -> *const c_void;
        fn CFArrayCreate(
            allocator: CFAllocatorRef,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
        fn CFDictionaryCreateMutable(
            allocator: CFAllocatorRef,
            capacity: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFMutableDictionaryRef;
        fn CFDictionarySetValue(
            the_dict: CFMutableDictionaryRef,
            key: *const c_void,
            value: *const c_void,
        );
        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFNumberCreate(
            allocator: CFAllocatorRef,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> CFNumberRef;
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOHIDManagerCreate(allocator: CFAllocatorRef, options: u32) -> IOHIDManagerRef;
        fn IOHIDManagerSetDeviceMatchingMultiple(manager: IOHIDManagerRef, multiple: CFArrayRef);
        fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: u32) -> i32;
        fn IOHIDManagerClose(manager: IOHIDManagerRef, options: u32) -> i32;
        fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
        fn IOHIDDeviceCopyMatchingElements(
            device: IOHIDDeviceRef,
            matching: CFDictionaryRef,
            options: u32,
        ) -> CFArrayRef;
        fn IOHIDDeviceGetValue(
            device: IOHIDDeviceRef,
            element: IOHIDElementRef,
            p_value: *mut IOHIDValueRef,
        ) -> i32;
        fn IOHIDElementGetUsagePage(element: IOHIDElementRef) -> u32;
        fn IOHIDElementGetUsage(element: IOHIDElementRef) -> u32;
        fn IOHIDValueGetIntegerValue(value: IOHIDValueRef) -> isize;
    }

    unsafe fn make_usage_dict(page: i32, usage: i32) -> CFMutableDictionaryRef {
        unsafe {
            let dict = CFDictionaryCreateMutable(
                kCFAllocatorDefault,
                2,
                &raw const kCFTypeDictionaryKeyCallBacks as *const c_void,
                &raw const kCFTypeDictionaryValueCallBacks as *const c_void,
            );
            let k_page = CFStringCreateWithCString(
                kCFAllocatorDefault,
                c"DeviceUsagePage".as_ptr(),
                0x0800_0100, // kCFStringEncodingUTF8
            );
            let k_usage = CFStringCreateWithCString(
                kCFAllocatorDefault,
                c"DeviceUsage".as_ptr(),
                0x0800_0100,
            );
            let n_page = CFNumberCreate(
                kCFAllocatorDefault,
                K_CF_NUMBER_SINT32_TYPE,
                &page as *const i32 as *const c_void,
            );
            let n_usage = CFNumberCreate(
                kCFAllocatorDefault,
                K_CF_NUMBER_SINT32_TYPE,
                &usage as *const i32 as *const c_void,
            );
            CFDictionarySetValue(dict, k_page, n_page);
            CFDictionarySetValue(dict, k_usage, n_usage);
            CFRelease(k_page);
            CFRelease(k_usage);
            CFRelease(n_page);
            CFRelease(n_usage);
            dict
        }
    }

    pub struct GamepadPoller {
        manager: IOHIDManagerRef,
        prev_mask: u32,
        connected: bool,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let manager = unsafe {
                let mgr = IOHIDManagerCreate(kCFAllocatorDefault, 0);
                if !mgr.is_null() {
                    let d1 = make_usage_dict(K_HID_PAGE_GENERIC_DESKTOP, K_HID_USAGE_GD_JOYSTICK);
                    let d2 = make_usage_dict(K_HID_PAGE_GENERIC_DESKTOP, K_HID_USAGE_GD_GAMEPAD);
                    let vals = [d1 as *const c_void, d2 as *const c_void];
                    let arr = CFArrayCreate(
                        kCFAllocatorDefault,
                        vals.as_ptr(),
                        2,
                        &raw const kCFTypeArrayCallBacks as *const c_void,
                    );
                    IOHIDManagerSetDeviceMatchingMultiple(mgr, arr);
                    CFRelease(arr);
                    CFRelease(d1 as *const c_void);
                    CFRelease(d2 as *const c_void);
                    if IOHIDManagerOpen(mgr, 0) != 0 {
                        CFRelease(mgr as *const c_void);
                        ptr::null_mut()
                    } else {
                        mgr
                    }
                } else {
                    ptr::null_mut()
                }
            };
            let mut p = Self {
                manager,
                prev_mask: 0,
                connected: false,
            };
            let _ = p.poll();
            p
        }

        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            if self.manager.is_null() {
                return Vec::new();
            }
            let mut mask = 0u32;
            let mut any_device = false;
            unsafe {
                let set = IOHIDManagerCopyDevices(self.manager);
                if !set.is_null() {
                    let count = CFSetGetCount(set);
                    if count > 0 {
                        any_device = true;
                        let mut devs = vec![ptr::null::<c_void>(); count as usize];
                        CFSetGetValues(set, devs.as_mut_ptr());
                        for dev in devs {
                            let elems = IOHIDDeviceCopyMatchingElements(
                                dev as IOHIDDeviceRef,
                                ptr::null(),
                                0,
                            );
                            if !elems.is_null() {
                                let ec = CFArrayGetCount(elems);
                                for ei in 0..ec {
                                    let el = CFArrayGetValueAtIndex(elems, ei) as IOHIDElementRef;
                                    if IOHIDElementGetUsagePage(el) == K_HID_PAGE_BUTTON {
                                        let usage = IOHIDElementGetUsage(el);
                                        if (1..=32).contains(&usage) {
                                            let mut val: IOHIDValueRef = ptr::null_mut();
                                            if IOHIDDeviceGetValue(
                                                dev as IOHIDDeviceRef,
                                                el,
                                                &mut val,
                                            ) == 0
                                                && !val.is_null()
                                                && IOHIDValueGetIntegerValue(val) != 0
                                            {
                                                mask |= 1u32 << (usage - 1);
                                            }
                                        }
                                    }
                                }
                                CFRelease(elems);
                            }
                        }
                    }
                    CFRelease(set);
                }
            }
            self.connected = any_device;
            let mut events = Vec::new();
            let diff = mask ^ self.prev_mask;
            if diff != 0 {
                for b in 0..32u8 {
                    let bit = 1u32 << b;
                    if (diff & bit) != 0 {
                        events.push(GamepadButtonEvent {
                            button: b,
                            pressed: (mask & bit) != 0,
                        });
                    }
                }
                self.prev_mask = mask;
            }
            events
        }

        pub fn axes(&self) -> super::GamepadAxes {
            super::GamepadAxes::default()
        }

        pub fn is_connected(&self) -> bool {
            self.connected
        }

        pub fn device_name(&self) -> Option<&str> {
            if self.connected {
                Some("USB ARCADE CONTROLLER")
            } else {
                None
            }
        }

        pub fn held_mask(&self) -> u32 {
            self.prev_mask
        }
    }

    impl Drop for GamepadPoller {
        fn drop(&mut self) {
            if !self.manager.is_null() {
                unsafe {
                    IOHIDManagerClose(self.manager, 0);
                    CFRelease(self.manager as *const c_void);
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
mod platform {
    use super::{GamepadAxes, GamepadButtonEvent};
    pub struct GamepadPoller;
    impl GamepadPoller {
        pub fn new() -> Self {
            Self
        }
        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            Vec::new()
        }
        pub fn axes(&self) -> GamepadAxes {
            GamepadAxes::default()
        }
        pub fn is_connected(&self) -> bool {
            false
        }
        pub fn device_name(&self) -> Option<&str> {
            None
        }
        pub fn held_mask(&self) -> u32 {
            0
        }
    }
}

pub use platform::GamepadPoller;
