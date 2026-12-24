//! Zero-dependency cross-platform USB joystick / arcade button driver.
//!
//! Specifically supports the **FightBox R5 USB Arcade Spinner Controller** (Arduino Pro Micro
//! exposing a USB mouse for the Omron optical encoder + a 10-button USB joystick for the
//! Sanwa OBSF-24/30 push buttons), as well as any standard USB arcade encoder or gamepad:
//! - **Linux**: non-blocking `/dev/input/js0..js7` kernel joystick interface (`js_event`)
//! - **Windows**: `winmm.dll` `joyGetPosEx` multimedia joystick API (`JOYSTICKID1..16`)
//! - **macOS**: `IOKit` `IOHIDManager` USB HID joystick/gamepad button polling

/// One button transition reported by a connected USB joystick / arcade controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GamepadButtonEvent {
    pub button: u8, // 0-based button index (0..31)
    pub pressed: bool,
}

#[cfg(target_os = "linux")]
mod platform {
    use super::GamepadButtonEvent;
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    const O_NONBLOCK: i32 = 0x800;
    const JS_EVENT_BUTTON: u8 = 0x01;
    const JS_EVENT_INIT: u8 = 0x80;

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
    }

    pub struct GamepadPoller {
        devices: Vec<JsDevice>,
        buttons_held: u32,
        rescan_counter: u32,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let mut p = Self {
                devices: Vec::new(),
                buttons_held: 0,
                rescan_counter: 0,
            };
            p.scan();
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
                self.devices.push(JsDevice {
                    index: idx,
                    file,
                    name,
                });
            }
        }

        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            self.rescan_counter = self.rescan_counter.wrapping_add(1);
            // Hot-plug scan every ~3 seconds ONLY when no USB controller is currently connected,
            // avoiding 7 unnecessary `/dev/input/js*` open() syscalls every second during gameplay!
            if self.devices.is_empty() && self.rescan_counter % 180 == 0 {
                self.scan();
            }

            let mut events = Vec::new();
            let mut buf = [0u8; 8];
            let mut disconnected = Vec::new();

            for (di, dev) in self.devices.iter_mut().enumerate() {
                loop {
                    match dev.file.read(&mut buf) {
                        Ok(8) => {
                            let value = i16::from_le_bytes([buf[4], buf[5]]);
                            let kind = buf[6];
                            let number = buf[7];
                            if (kind & JS_EVENT_BUTTON) != 0 && number < 32 {
                                let is_init = (kind & JS_EVENT_INIT) != 0;
                                let pressed = value != 0;
                                let bit = 1u32 << number;
                                if pressed {
                                    self.buttons_held |= bit;
                                } else {
                                    self.buttons_held &= !bit;
                                }
                                if !is_init {
                                    events.push(GamepadButtonEvent {
                                        button: number,
                                        pressed,
                                    });
                                }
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
            if self.devices.is_empty() {
                self.buttons_held = 0;
            }
            events
        }

        pub fn is_connected(&self) -> bool {
            !self.devices.is_empty()
        }

        pub fn device_name(&self) -> Option<&str> {
            // Prefer Arduino / FightBox / Spinner device name if multiple joysticks exist
            self.devices
                .iter()
                .find(|d| {
                    let u = d.name.to_ascii_uppercase();
                    u.contains("ARDUINO") || u.contains("FIGHTBOX") || u.contains("SPINNER")
                })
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
    use super::GamepadButtonEvent;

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

    const JOY_RETURNBUTTONS: u32 = 0x0000_0080;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn joyGetPosEx(u_joy_id: u32, pji: *mut JoyInfoEx) -> u32;
    }

    pub struct GamepadPoller {
        prev_mask: u32,
        connected: bool,
    }

    impl GamepadPoller {
        pub fn new() -> Self {
            let mut p = Self {
                prev_mask: 0,
                connected: false,
            };
            let _ = p.poll();
            p
        }

        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            let mut mask = 0u32;
            let mut any_ok = false;
            for joy_id in 0..16u32 {
                let mut info = JoyInfoEx {
                    dw_size: std::mem::size_of::<JoyInfoEx>() as u32,
                    dw_flags: JOY_RETURNBUTTONS,
                    dw_xpos: 0,
                    dw_ypos: 0,
                    dw_zpos: 0,
                    dw_rpos: 0,
                    dw_upos: 0,
                    dw_vpos: 0,
                    dw_buttons: 0,
                    dw_button_number: 0,
                    dw_pov: 0,
                    dw_reserved1: 0,
                    dw_reserved2: 0,
                };
                let rc = unsafe { joyGetPosEx(joy_id, &mut info) };
                if rc == 0 {
                    any_ok = true;
                    mask |= info.dw_buttons;
                }
            }
            self.connected = any_ok;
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
    use super::GamepadButtonEvent;
    pub struct GamepadPoller;
    impl GamepadPoller {
        pub fn new() -> Self {
            Self
        }
        pub fn poll(&mut self) -> Vec<GamepadButtonEvent> {
            Vec::new()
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
