//! iOS 시뮬레이터 화면 받기. serve-sim 0.1.47(Apache-2.0, Copyright Evan Bacon,
//! https://github.com/EvanBacon/serve-sim)의 `Sources/SimNative/FrameCapture.swift`·`SimFrameworks.swift`·`Xcode.swift`·
//! `VideoEncoder.swift`와 `Sources/SimNativeSupport/FramebufferSurfaceSelector.swift`·`DeviceDisplaySizes.swift`를 Rust(objc2)로
//! 옮긴 것이다. Apache License 2.0 전문과 고지는 앱 묶음의 NOTICE에 있다.
//!
//! 방식은 원본과 같다: CoreSimulator·SimulatorKit 비공개 프레임워크를 런타임에 `dlopen`하고, 기기 IO 포트 중
//! `com.apple.framebuffer.display` 디스크립터마다 화면 콜백(`registerScreenCallbacks…`)을 걸어 `framebufferSurface`(IOSurface)를
//! 받는다. 콜백으로 이벤트를 받고, 화면이 안 바뀌는 동안에도 200ms마다 한 장씩 내보낸다(늦게 붙은 쪽이 현재 화면을 받도록).
//!
//! 원본과 다른 점(동작은 같다):
//! - 원본은 프레임을 CVPixelBuffer로 감싸 복사한 뒤 JPEG(또는 H.264)로 인코딩한다. 여기서는 JPEG만 쓰고 IOSurface를 직접 잠가
//!   읽어 같은 스레드에서 인코딩하므로 CVPixelBuffer 단계가 없다. 인코딩이 느리면 그 사이 온 콜백은 한 번으로 합쳐진다(원본의
//!   `bufferingNewest(1)`과 같다).
//! - 긴 변이 `max_edge`를 넘으면 줄여서 인코딩한다.
//! - 접이식 기기(iPhone Duo)용 '고른 화면 크기'(`preferredScreenSize`)는 옮기지 않았다.
//! - `capabilities.plist`는 `plutil`로 JSON으로 바꿔 읽는다.
//!
//! `unsafe`는 전부 "객체 포인터가 그 호출 동안 살아 있고, 셀렉터가 SimulatorKit 쪽에 있다"에 기댄다. 모든 호출은 `respondsToSelector:`를
//! 먼저 확인하거나 원본이 같은 셀렉터를 쓴 곳에서만 한다.

#![cfg(target_os = "macos")]

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use block2::{ManualBlockEncoding, RcBlock};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::{Encode, Encoding, RefEncode, class, msg_send, sel};
use serde_json::Value;

type Id = Retained<AnyObject>;

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {}

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceGetWidth(surface: *const c_void) -> usize;
    fn IOSurfaceGetHeight(surface: *const c_void) -> usize;
    fn IOSurfaceGetSeed(surface: *const c_void) -> u32;
    fn IOSurfaceGetBytesPerRow(surface: *const c_void) -> usize;
    fn IOSurfaceGetBaseAddress(surface: *const c_void) -> *mut c_void;
    fn IOSurfaceLock(surface: *const c_void, options: u32, seed: *mut u32) -> i32;
    fn IOSurfaceUnlock(surface: *const c_void, options: u32, seed: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
    ) -> *mut c_void;
    fn CGBitmapContextCreateImage(context: *mut c_void) -> *mut c_void;
    fn CGContextSetInterpolationQuality(context: *mut c_void, quality: i32);
    fn CGContextDrawImage(context: *mut c_void, rect: CGRect, image: *mut c_void);
    fn CGContextRelease(context: *mut c_void);
    fn CGImageRelease(image: *mut c_void);
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    static kCGImageDestinationLossyCompressionQuality: *const c_void;
    fn CGImageDestinationCreateWithData(
        data: *mut c_void,
        uti: *const c_void,
        count: usize,
        options: *const c_void,
    ) -> *mut c_void;
    fn CGImageDestinationAddImage(dest: *mut c_void, image: *mut c_void, properties: *const c_void);
    fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
}

/// `kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst`(BGRX). 시뮬레이터 프레임버퍼가 BGRA이고 JPEG에는 알파가 없다.
const BITMAP_BGRX: u32 = (2 << 12) | 6;
/// `kCGInterpolationLow`.
const INTERPOLATION_LOW: i32 = 2;
/// `kIOSurfaceLockReadOnly`.
const SURFACE_READ_ONLY: u32 = 1;
/// 화면이 안 바뀌어도 이 간격마다 한 장 내보낸다(원본 `idleInterval`).
const IDLE_INTERVAL: Duration = Duration::from_millis(200);
const FRAMEBUFFER_PORT: &str = "com.apple.framebuffer.display";

// ---------------------------------------------------------------------------------------------------------------------
// 화면 고르기(FramebufferSurfaceSelector.swift)

/// 프레임버퍼 하나의 크기(픽셀).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceSize {
    pub width: usize,
    pub height: usize,
}

impl SurfaceSize {
    fn is_live(self) -> bool {
        self.width > 0 && self.height > 0
    }

    /// 가로·세로를 바꾼 것도 같은 화면으로 본다(회전).
    fn matches(self, other: SurfaceSize) -> bool {
        (self.width == other.width && self.height == other.height)
            || (self.width == other.height && self.height == other.width)
    }

    fn area(self) -> u64 {
        self.width as u64 * self.height as u64
    }
}

/// 기기 종류의 실제 화면 크기와 맞는 프레임버퍼를 고른다. Xcode 27은 창 크기를 바꾸는 동안 7680x4320 같은 표시용 표면을 하나 더 내놓으므로
/// '가장 큰 것'을 고르면 기기가 아닌 화면을 받는다. 맞는 것이 없으면 가장 큰 살아 있는 표면으로 되돌아간다. 인덱스와 '기대 크기와 맞았는지'를 돌려준다.
pub fn select_surface(
    candidates: &[SurfaceSize],
    expected: &[SurfaceSize],
) -> Option<(usize, bool)> {
    let live: Vec<usize> = (0..candidates.len())
        .filter(|&i| candidates[i].is_live())
        .collect();
    if live.is_empty() {
        return None;
    }
    let best_expected = live
        .iter()
        .copied()
        .filter(|&i| {
            expected
                .iter()
                .any(|e| e.is_live() && candidates[i].matches(*e))
        })
        .min_by_key(|&i| candidates[i].area());
    if let Some(i) = best_expected {
        return Some((i, true));
    }
    let largest = live.iter().copied().max_by_key(|&i| candidates[i].area())?;
    Some((largest, false))
}

/// `capabilities.plist`(JSON으로 바꾼 것)에서 기기 화면의 실제 픽셀 크기를 모은다. 접이식은 둘 이상이다. 손 닿는 디지타이저가 있고
/// 외곽 식별자(chrome)가 있는 내장 화면만 센다(표시용 표면은 식별자가 없다).
pub fn native_sizes_from_capabilities(root: &Value) -> Vec<SurfaceSize> {
    let capabilities = root.get("capabilities").unwrap_or(root);
    let Some(displays) = capabilities.get("displays").and_then(Value::as_array) else {
        return Vec::new();
    };
    displays
        .iter()
        .filter(|d| d.get("displayType").and_then(Value::as_str) == Some("integrated"))
        .filter(|d| d.get("hasDigitizer").is_some_and(truthy))
        .filter(|d| {
            d.get("chromeIdentifier")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
        .filter_map(|d| {
            let width = number(d.get("width")?)?;
            let height = number(d.get("height")?)?;
            (width > 0 && height > 0).then_some(SurfaceSize { width, height })
        })
        .collect()
}

fn truthy(v: &Value) -> bool {
    v.as_bool()
        .unwrap_or_else(|| v.as_i64().is_some_and(|n| n != 0))
}

fn number(v: &Value) -> Option<usize> {
    v.as_u64()
        .or_else(|| v.as_f64().map(|f| f.round() as u64))
        .map(|n| n as usize)
}

// ---------------------------------------------------------------------------------------------------------------------
// 프레임워크 읽기와 기기 찾기(SimFrameworks.swift, Xcode.swift, FrameCapture.findSimDevice)

/// 쓰는 Xcode의 Developer 폴더(`xcode-select -p`). 못 읽으면 기본 설치 위치다.
fn developer_dir() -> String {
    const FALLBACK: &str = "/Applications/Xcode.app/Contents/Developer";
    std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| FALLBACK.to_string())
}

/// CoreSimulator와 SimulatorKit을 프로세스에 읽는다. 비공개 프레임워크라 링크하지 않고 ObjC 런타임으로만 쓴다. Xcode 27은
/// SimulatorKit을 `Contents/SharedFrameworks`로 옮겼다. 프로세스당 한 번만 한다(화면 받기·전원 단추가 부를 때마다 읽지 않는다).
pub(super) fn load_frameworks() {
    static LOADED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    LOADED.get_or_init(load_frameworks_once);
}

fn load_frameworks_once() {
    let dev = developer_dir();
    let candidates = [
        "/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator".to_string(),
        format!("{dev}/Library/PrivateFrameworks/CoreSimulator.framework/CoreSimulator"),
        format!("{dev}/../SharedFrameworks/SimulatorKit.framework/SimulatorKit"),
        format!("{dev}/Library/PrivateFrameworks/SimulatorKit.framework/SimulatorKit"),
    ];
    for path in candidates {
        if let Ok(c) = CString::new(path) {
            // 실패는 무시한다(후보 중 일부만 있다).
            unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW) };
        }
    }
}

fn nsstring(s: &str) -> Id {
    let c = CString::new(s.replace('\0', "")).expect("no NUL");
    unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

fn rust_string(obj: &AnyObject) -> String {
    unsafe {
        let p: *const c_char = msg_send![obj, UTF8String];
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

fn responds(obj: &AnyObject, sel: Sel) -> bool {
    unsafe { msg_send![obj, respondsToSelector: sel] }
}

/// 키 값 읽기. 모르는 키는 ObjC 예외를 던지므로, 같은 이름의 접근자가 있을 때만 읽는다.
fn kvc(obj: &AnyObject, key: &str) -> Option<Id> {
    let c = CString::new(key).ok()?;
    if !responds(obj, Sel::register(&c)) {
        return None;
    }
    unsafe { msg_send![obj, valueForKey: &*nsstring(key)] }
}

fn array_items(array: &AnyObject) -> Vec<Id> {
    unsafe {
        let count: usize = msg_send![array, count];
        (0..count)
            .filter_map(|i| msg_send![array, objectAtIndex: i])
            .collect()
    }
}

pub(super) fn find_device(udid: &str) -> Option<Id> {
    let class = AnyClass::get(c"SimServiceContext")?;
    unsafe {
        let dir = nsstring(&developer_dir());
        let context: Option<Id> = msg_send![class, sharedServiceContextForDeveloperDir: &*dir, error: null_mut::<*mut AnyObject>()];
        let context = context?;
        let set: Option<Id> =
            msg_send![&*context, defaultDeviceSetWithError: null_mut::<*mut AnyObject>()];
        let devices = kvc(&*set?, "devices")?;
        array_items(&devices).into_iter().find(|d| {
            kvc(d, "UDID").is_some_and(|uuid| {
                let s: Id = msg_send![&*uuid, UUIDString];
                rust_string(&s).eq_ignore_ascii_case(udid)
            })
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

unsafe impl Encode for CGSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]);
}
unsafe impl RefEncode for CGSize {
    const ENCODING_REF: Encoding = Encoding::Pointer(&<Self as Encode>::ENCODING);
}

/// 기기 종류가 가진 화면의 실제 크기들. 능력 파일을 먼저 보고, 없으면 `mainScreenSize`다.
fn native_screen_sizes(device: &AnyObject) -> Vec<SurfaceSize> {
    let device_type: Option<Id> = unsafe { msg_send![device, deviceType] };
    let Some(device_type) = device_type else {
        return Vec::new();
    };
    let bundle = kvc(&device_type, "bundlePath")
        .map(|s| rust_string(&s))
        .or_else(|| {
            let url = kvc(&device_type, "bundleURL")?;
            let path: Id = unsafe { msg_send![&*url, path] };
            Some(rust_string(&path))
        });
    if let Some(bundle) = bundle {
        let plist = std::path::Path::new(&bundle).join("Contents/Resources/capabilities.plist");
        let json = std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&plist)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
        if let Some(sizes) = json
            .map(|v| native_sizes_from_capabilities(&v))
            .filter(|s| !s.is_empty())
        {
            return sizes;
        }
    }
    if responds(&device_type, sel!(mainScreenSize)) {
        let size: CGSize = unsafe { msg_send![&*device_type, mainScreenSize] };
        let (w, h) = (size.width.round(), size.height.round());
        if size.width.is_finite() && size.height.is_finite() && w > 0.0 && h > 0.0 {
            return vec![SurfaceSize {
                width: w as usize,
                height: h as usize,
            }];
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------------------------------------------------------------
// 프레임 하나를 JPEG로(VideoEncoder.swift)

#[derive(Debug, Clone)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    /// 콜백이 온 뒤(또는 한 장 내보내기로 정한 뒤) JPEG가 다 만들어질 때까지.
    pub encode_ms: f32,
}

/// 줄인 크기: 긴 변이 `max_edge`를 넘으면 비율을 지켜 줄이고, 아니면 그대로다.
pub fn fit_size(width: usize, height: usize, max_edge: usize) -> (usize, usize) {
    let long = width.max(height);
    if max_edge == 0 || long <= max_edge {
        return (width, height);
    }
    let scale = max_edge as f64 / long as f64;
    (
        ((width as f64 * scale).round() as usize).max(1),
        ((height as f64 * scale).round() as usize).max(1),
    )
}

/// IOSurface 하나를 잠가 읽어 JPEG로 만든다.
unsafe fn encode_surface(surface: *const c_void, max_edge: usize, quality: f64) -> Option<Frame> {
    unsafe {
        let (w, h) = (IOSurfaceGetWidth(surface), IOSurfaceGetHeight(surface));
        if w == 0 || h == 0 {
            return None;
        }
        if IOSurfaceLock(surface, SURFACE_READ_ONLY, null_mut()) != 0 {
            return None;
        }
        let space = CGColorSpaceCreateDeviceRGB();
        let source_ctx = CGBitmapContextCreate(
            IOSurfaceGetBaseAddress(surface),
            w,
            h,
            8,
            IOSurfaceGetBytesPerRow(surface),
            space,
            BITMAP_BGRX,
        );
        let mut result = None;
        if !source_ctx.is_null() {
            let source = CGBitmapContextCreateImage(source_ctx);
            if !source.is_null() {
                let (tw, th) = fit_size(w, h, max_edge);
                let mut scaled_ctx = null_mut();
                let image = if (tw, th) == (w, h) {
                    source
                } else {
                    scaled_ctx =
                        CGBitmapContextCreate(null_mut(), tw, th, 8, 0, space, BITMAP_BGRX);
                    if scaled_ctx.is_null() {
                        null_mut()
                    } else {
                        CGContextSetInterpolationQuality(scaled_ctx, INTERPOLATION_LOW);
                        CGContextDrawImage(
                            scaled_ctx,
                            CGRect {
                                x: 0.0,
                                y: 0.0,
                                w: tw as f64,
                                h: th as f64,
                            },
                            source,
                        );
                        CGBitmapContextCreateImage(scaled_ctx)
                    }
                };
                if !image.is_null() {
                    result = jpeg_of(image, quality).map(|jpeg| Frame {
                        jpeg,
                        encode_ms: 0.0,
                    });
                    if image != source {
                        CGImageRelease(image);
                    }
                }
                if !scaled_ctx.is_null() {
                    CGContextRelease(scaled_ctx);
                }
                CGImageRelease(source);
            }
            CGContextRelease(source_ctx);
        }
        CGColorSpaceRelease(space);
        IOSurfaceUnlock(surface, SURFACE_READ_ONLY, null_mut());
        result
    }
}

unsafe fn jpeg_of(image: *mut c_void, quality: f64) -> Option<Vec<u8>> {
    unsafe {
        let data: Id = msg_send![class!(NSMutableData), data];
        let uti = nsstring("public.jpeg");
        let dest = CGImageDestinationCreateWithData(
            Retained::as_ptr(&data) as *mut c_void,
            Retained::as_ptr(&uti) as *const c_void,
            1,
            null(),
        );
        if dest.is_null() {
            return None;
        }
        let number: Id = msg_send![class!(NSNumber), numberWithDouble: quality];
        let properties: Id = msg_send![
            class!(NSDictionary),
            dictionaryWithObject: &*number,
            forKey: kCGImageDestinationLossyCompressionQuality as *const AnyObject
        ];
        CGImageDestinationAddImage(dest, image, Retained::as_ptr(&properties) as *const c_void);
        let ok = CGImageDestinationFinalize(dest);
        CFRelease(dest);
        if !ok {
            return None;
        }
        let len: usize = msg_send![&*data, length];
        let ptr: *const u8 = msg_send![&*data, bytes];
        Some(std::slice::from_raw_parts(ptr, len).to_vec())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 화면 받기(FrameCapture.swift)

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// 긴 변이 이 값을 넘으면 줄인다.
    pub max_edge: usize,
    /// JPEG 품질(0~1).
    pub quality: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_edge: 1280,
            quality: 0.7,
        }
    }
}

/// 콜백 스레드에서 인코딩 스레드를 깨우는 신호.
#[derive(Default)]
struct Signal {
    dirty: Mutex<Option<Instant>>,
    cv: Condvar,
}

impl Signal {
    fn notify(&self) {
        let mut dirty = self.dirty.lock().unwrap();
        dirty.get_or_insert_with(Instant::now);
        self.cv.notify_one();
    }

    /// 신호가 오거나 `IDLE_INTERVAL`이 지날 때까지 기다린다. 신호로 깼으면 그 신호가 선 시각을 돌려준다.
    fn wait(&self) -> Option<Instant> {
        let guard = self.dirty.lock().unwrap();
        let (mut guard, _) = self
            .cv
            .wait_timeout_while(guard, IDLE_INTERVAL, |d| d.is_none())
            .unwrap();
        guard.take()
    }
}

/// 화면 콜백 블록의 서명(`void (^)(void)`). 디스크립터가 원격 프록시(ROCKit)라 블록에 서명이 없으면 호출을 넘기지 못하고 예외를 던진다.
struct VoidBlock;

// SAFETY: 인자 없고 반환 없는 블록의 인코딩이다(64비트).
unsafe impl ManualBlockEncoding for VoidBlock {
    type Arguments = ();
    type Return = ();
    const ENCODING_CSTR: &'static CStr = c"v8@?0";
}

fn void_block(f: impl Fn() + 'static) -> RcBlock<dyn Fn()> {
    RcBlock::with_encoding::<_, _, _, VoidBlock>(f)
}

/// 화면 콜백을 건 디스크립터 하나. 버리면 콜백을 푼다.
struct Registration {
    descriptor: Id,
    uuid: Id,
    /// SimulatorKit이 복사해 쥐지만 우리도 살려 둔다.
    _blocks: [RcBlock<dyn Fn()>; 3],
}

impl Drop for Registration {
    fn drop(&mut self) {
        if responds(&self.descriptor, sel!(unregisterScreenCallbacksWithUUID:)) {
            unsafe {
                let _: () =
                    msg_send![&*self.descriptor, unregisterScreenCallbacksWithUUID: &*self.uuid];
            }
        }
    }
}

/// 콜백을 받는 직렬 디스패치 큐. 콜백을 다 푼 뒤에 버려야 하므로 `Registration`보다 먼저 만든다.
struct Queue(*mut c_void);

impl Drop for Queue {
    fn drop(&mut self) {
        unsafe { dispatch_release(self.0) };
    }
}

fn framebuffer_descriptors(io: &AnyObject) -> Result<Vec<Id>, String> {
    let ports = kvc(io, "deviceIOPorts").ok_or("IO 포트를 읽지 못했다")?;
    let mut found = Vec::new();
    for port in array_items(&ports) {
        if !responds(&port, sel!(portIdentifier)) || !responds(&port, sel!(descriptor)) {
            continue;
        }
        let identifier: Option<Id> = unsafe { msg_send![&*port, portIdentifier] };
        if identifier.is_none_or(|i| {
            let description: Id = unsafe { msg_send![&*i, description] };
            rust_string(&description) != FRAMEBUFFER_PORT
        }) {
            continue;
        }
        let descriptor: Option<Id> = unsafe { msg_send![&*port, descriptor] };
        if let Some(d) = descriptor.filter(|d| responds(d, sel!(framebufferSurface))) {
            found.push(d);
        }
    }
    if found.is_empty() {
        Err("프레임버퍼 디스플레이를 찾지 못했다".into())
    } else {
        Ok(found)
    }
}

/// 디스크립터를 (다시) 찾아 화면 콜백을 건다. 콜백을 걸어야 SimulatorKit이 표시 파이프라인을 이쪽으로 이어 `framebufferSurface`를 채운다.
fn wire_up(
    io: &AnyObject,
    queue: &Queue,
    signal: &Arc<Signal>,
) -> Result<Vec<Registration>, String> {
    if responds(io, sel!(updateIOPorts)) {
        unsafe {
            let _: () = msg_send![io, updateIOPorts];
        }
    }
    let mut registrations = Vec::new();
    for descriptor in framebuffer_descriptors(io)? {
        if !responds(
            &descriptor,
            sel!(registerScreenCallbacksWithUUID:callbackQueue:frameCallback:surfacesChangedCallback:propertiesChangedCallback:),
        ) {
            return Err("디스크립터가 화면 콜백을 지원하지 않는다".into());
        }
        let uuid: Id = unsafe { msg_send![class!(NSUUID), UUID] };
        let notify = || {
            let signal = signal.clone();
            void_block(move || signal.notify())
        };
        let frame = notify();
        let surfaces = notify();
        let properties = void_block(|| {});
        unsafe {
            let _: () = msg_send![
                &*descriptor,
                registerScreenCallbacksWithUUID: &*uuid,
                callbackQueue: queue.0 as *mut AnyObject,
                frameCallback: &*frame,
                surfacesChangedCallback: &*surfaces,
                propertiesChangedCallback: &*properties
            ];
        }
        registrations.push(Registration {
            descriptor,
            uuid,
            _blocks: [frame, surfaces, properties],
        });
    }
    Ok(registrations)
}

/// 소유한 프레임버퍼 표면(IOSurface) 하나. SimulatorKit이 표면을 다시 만들거나 되돌려 쓰는 동안에도 크기 조회·잠금·인코딩이 끝날 때까지
/// 같은 표면이 살아 있도록 가져올 때 retain하고 버릴 때 release한다(`Retained`).
struct Surface(Id);

impl Surface {
    fn ptr(&self) -> *const c_void {
        Retained::as_ptr(&self.0) as *const c_void
    }

    fn size(&self) -> SurfaceSize {
        unsafe {
            SurfaceSize {
                width: IOSurfaceGetWidth(self.ptr()),
                height: IOSurfaceGetHeight(self.ptr()),
            }
        }
    }
}

/// 디스크립터가 지금 가진 표면을 소유 참조로 가져온다(없으면 `None`).
fn surface_of(descriptor: &AnyObject) -> Option<Surface> {
    let surface: Option<Id> = unsafe { msg_send![descriptor, framebufferSurface] };
    surface.map(Surface)
}

/// 살아 있는 표면 중 기기 화면과 맞는 것을 고른다(없으면 가장 큰 것). 고른 표면만 소유해 돌려주고 나머지는 바로 놓는다.
/// 이 한 번 가져온 표면으로 크기 조회·seed·잠금·인코딩을 모두 한다(그 사이 표면이 바뀌어도 같은 것을 본다).
fn best_surface(
    registrations: &[Registration],
    expected: &[SurfaceSize],
) -> Option<(usize, Surface)> {
    let mut surfaces: Vec<Option<Surface>> = registrations
        .iter()
        .map(|r| surface_of(&r.descriptor))
        .collect();
    let sizes: Vec<SurfaceSize> = surfaces
        .iter()
        .map(|s| {
            s.as_ref().map_or(
                SurfaceSize {
                    width: 0,
                    height: 0,
                },
                Surface::size,
            )
        })
        .collect();
    let (index, _) = select_surface(&sizes, expected)?;
    surfaces[index].take().map(|surface| (index, surface))
}

/// 시뮬레이터 하나의 화면을 받는 중인 세션. 버리면 멈춘다.
pub struct IosCapture {
    stop: Arc<AtomicBool>,
    signal: Arc<Signal>,
    thread: Option<JoinHandle<()>>,
}

impl IosCapture {
    /// 켜진 시뮬레이터(`udid`)의 화면을 받기 시작한다. 준비(프레임워크 읽기·기기 찾기·콜백 걸기)가 끝나기까지 기다리고, 실패하면
    /// 그 사유를 돌려준다. 프레임은 `on_frame`이 받는다(받는 스레드는 하나다).
    pub fn start(
        udid: &str,
        options: Options,
        on_frame: impl Fn(Frame) + Send + 'static,
    ) -> Result<IosCapture, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let signal = Arc::new(Signal::default());
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let thread = {
            let (stop, signal, udid) = (stop.clone(), signal.clone(), udid.to_string());
            std::thread::Builder::new()
                .name("mobile-ios-capture".into())
                .spawn(move || capture_thread(&udid, options, &stop, &signal, &ready_tx, &on_frame))
                .map_err(|e| e.to_string())?
        };
        match ready_rx.recv_timeout(Duration::from_secs(20)) {
            Ok(Ok(())) => Ok(IosCapture {
                stop,
                signal,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                signal.notify();
                Err("화면 받기 준비 시간이 지났다".into())
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.signal.notify();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for IosCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn capture_thread(
    udid: &str,
    options: Options,
    stop: &AtomicBool,
    signal: &Arc<Signal>,
    ready: &mpsc::Sender<Result<(), String>>,
    on_frame: &dyn Fn(Frame),
) {
    load_frameworks();
    let queue =
        Queue(unsafe { dispatch_queue_create(c"agentbridge.mobile.frame".as_ptr(), null()) });
    let setup = autoreleasepool(
        |_| -> Result<(Id, Vec<SurfaceSize>, Vec<Registration>), String> {
            let device =
                find_device(udid).ok_or_else(|| format!("시뮬레이터 {udid}을(를) 찾지 못했다"))?;
            let state = kvc(&device, "stateString")
                .map(|s| rust_string(&s))
                .unwrap_or_else(|| "unknown".into());
            if state != "Booted" {
                return Err(format!("시뮬레이터가 켜져 있지 않다 (상태: {state})"));
            }
            let expected = native_screen_sizes(&device);
            let io: Id = unsafe { msg_send![&*device, io] };
            let registrations = wire_up(&io, &queue, signal)?;
            Ok((io, expected, registrations))
        },
    );
    let (io, expected, mut registrations) = match setup {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };

    let mut seeds: HashMap<usize, u32> = HashMap::new();
    let mut frames_sent: u64 = 0;
    let mut idle_ticks: u32 = 0;
    while !stop.load(Ordering::SeqCst) {
        let woke = signal.wait();
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let force = woke.is_none();
        let started = woke.unwrap_or_else(Instant::now);
        autoreleasepool(|_| {
            let Some((index, surface)) = best_surface(&registrations, &expected) else {
                return;
            };
            // 같은 내용을 되풀이해 인코딩하지 않는다. 다만 한 장도 못 보냈거나 `force`(한가한 간격)면 보낸다.
            let seed = unsafe { IOSurfaceGetSeed(surface.ptr()) };
            let changed = seeds.insert(index, seed) != Some(seed);
            if frames_sent > 0 && !changed && !force {
                return;
            }
            if let Some(mut frame) =
                unsafe { encode_surface(surface.ptr(), options.max_edge, options.quality) }
            {
                frame.encode_ms = started.elapsed().as_secs_f32() * 1000.0;
                frames_sent += 1;
                on_frame(frame);
            }
        });
        // 한 장도 못 받았으면 디스크립터가 낡은 것이다. 약 1초(5틱)마다 다시 건다.
        if frames_sent == 0 && force {
            idle_ticks += 1;
            if idle_ticks.is_multiple_of(5) {
                registrations.clear();
                if let Ok(fresh) = autoreleasepool(|_| wire_up(&io, &queue, signal)) {
                    registrations = fresh;
                }
            }
        }
    }
    registrations.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sz(width: usize, height: usize) -> SurfaceSize {
        SurfaceSize { width, height }
    }

    // 잡는 결함: 창 크기를 바꾸는 중 나오는 7680x4320 표시용 표면을 '가장 큰 것'으로 골라 기기가 아닌 화면을 보낸다.
    #[test]
    fn selects_native_screen_not_the_largest_presentation_surface() {
        let candidates = [sz(7680, 4320), sz(1206, 2622)];
        assert_eq!(
            select_surface(&candidates, &[sz(1206, 2622)]),
            Some((1, true))
        );
        // 기기 크기를 모르면 옛 동작(가장 큰 살아 있는 표면)이다. 죽은 표면(0x0)은 늘 제외한다.
        assert_eq!(
            select_surface(&[sz(0, 0), sz(1206, 2622), sz(640, 480)], &[]),
            Some((1, false))
        );
        assert_eq!(select_surface(&[sz(0, 0)], &[]), None);
    }

    // 잡는 결함: 접이식 기기에서 안쪽 큰 화면을 고르거나(작은 쪽이어야 한다), 표시용 표면(chrome 없음)을 기기 화면으로 센다.
    #[test]
    fn capabilities_list_only_integrated_digitizer_displays_with_chrome() {
        let root = json!({"capabilities": {"displays": [
            {"displayType": "integrated", "hasDigitizer": true, "chromeIdentifier": "cover", "width": 1398, "height": 2034},
            {"displayType": "integrated", "hasDigitizer": 1, "chromeIdentifier": "inner", "width": 2007.0, "height": 2853},
            {"displayType": "integrated", "hasDigitizer": true, "chromeIdentifier": "", "width": 7680, "height": 4320},
            {"displayType": "external", "hasDigitizer": true, "chromeIdentifier": "x", "width": 1, "height": 1}
        ]}});
        assert_eq!(
            native_sizes_from_capabilities(&root),
            [sz(1398, 2034), sz(2007, 2853)]
        );
        let candidates = [sz(2007, 2853), sz(1398, 2034)];
        assert_eq!(
            select_surface(&candidates, &native_sizes_from_capabilities(&root)),
            Some((1, true))
        );
    }

    // 잡는 결함: 줄일 때 비율이 틀어지거나, 작은 화면을 억지로 키운다.
    #[test]
    fn fit_size_keeps_aspect_and_never_enlarges() {
        assert_eq!(fit_size(1206, 2622, 1280), (589, 1280));
        assert_eq!(fit_size(2622, 1206, 1280), (1280, 589));
        assert_eq!(fit_size(800, 600, 1280), (800, 600));
    }

    /// 실측: 켜진 시뮬레이터(`AB_SIM_UDID`)에서 화면 받기가 초당 몇 장·몇 ms·CPU 얼마인지 잰다.
    /// `AB_SIM_UDID=<UDID> cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --release live_capture_measure -- --ignored --nocapture`
    #[test]
    #[ignore = "켜진 시뮬레이터가 필요하다"]
    fn live_capture_measure() {
        use std::sync::atomic::AtomicUsize;

        fn cpu_seconds() -> f64 {
            let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
            let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
            t(usage.ru_utime) + t(usage.ru_stime)
        }

        fn percentile(sorted: &[f32], p: f64) -> f32 {
            if sorted.is_empty() {
                return 0.0;
            }
            sorted[((sorted.len() - 1) as f64 * p).round() as usize]
        }

        let udid = std::env::var("AB_SIM_UDID").expect("AB_SIM_UDID");
        let max_edge: usize = std::env::var("AB_MAX_EDGE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1280);
        let frames: Arc<Mutex<Vec<(Instant, usize, f32)>>> = Arc::default();
        let sink = frames.clone();
        let _count = AtomicUsize::new(0);
        let mut capture = IosCapture::start(
            &udid,
            Options {
                max_edge,
                quality: 0.7,
            },
            move |f| {
                if let Ok(path) = std::env::var("AB_DUMP_JPEG") {
                    let _ = std::fs::write(path, &f.jpeg);
                }
                sink.lock()
                    .unwrap()
                    .push((Instant::now(), f.jpeg.len(), f.encode_ms));
            },
        )
        .expect("start");

        let report = |label: &str, from: usize, wall: f64, cpu: f64| {
            let all = frames.lock().unwrap();
            let slice = &all[from..];
            let mut enc: Vec<f32> = slice.iter().map(|f| f.2).collect();
            enc.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let bytes: usize = slice.iter().map(|f| f.1).sum();
            println!(
                "[{label}] max_edge={max_edge} frames={} fps={:.1} jpeg_avg={:.0}KB encode_ms p50={:.1} p95={:.1} max={:.1} cpu={:.0}% of one core",
                slice.len(),
                slice.len() as f64 / wall,
                if slice.is_empty() {
                    0.0
                } else {
                    bytes as f64 / slice.len() as f64 / 1024.0
                },
                percentile(&enc, 0.5),
                percentile(&enc, 0.95),
                enc.last().copied().unwrap_or(0.0),
                cpu / wall * 100.0,
            );
        };

        // 1) 아무것도 안 바뀔 때(한가한 간격).
        std::thread::sleep(Duration::from_secs(1));
        let from = frames.lock().unwrap().len();
        let (t0, c0) = (Instant::now(), cpu_seconds());
        std::thread::sleep(Duration::from_secs(8));
        report(
            "idle",
            from,
            t0.elapsed().as_secs_f64(),
            (cpu_seconds() - c0).max(0.0),
        );

        // 2) 화면이 계속 움직일 때: 설정 앱 ↔ 홈 화면을 번갈아 띄워 전환 애니메이션을 반복한다.
        let running = Arc::new(AtomicBool::new(true));
        let driver = {
            let (running, udid) = (running.clone(), udid.clone());
            std::thread::spawn(move || {
                let apps = ["com.apple.Preferences", "com.apple.springboard"];
                let mut i = 0;
                while running.load(Ordering::Relaxed) {
                    let _ = std::process::Command::new("xcrun")
                        .args(["simctl", "launch", &udid, apps[i % 2]])
                        .output();
                    i += 1;
                    std::thread::sleep(Duration::from_millis(900));
                }
            })
        };
        std::thread::sleep(Duration::from_secs(2));
        let from = frames.lock().unwrap().len();
        let (t0, c0) = (Instant::now(), cpu_seconds());
        std::thread::sleep(Duration::from_secs(12));
        report(
            "moving",
            from,
            t0.elapsed().as_secs_f64(),
            (cpu_seconds() - c0).max(0.0),
        );
        // 가장 바쁜 1초.
        {
            let all = frames.lock().unwrap();
            let slice = &all[from..];
            let mut best = 0;
            for (i, f) in slice.iter().enumerate() {
                let n = slice[i..]
                    .iter()
                    .take_while(|g| g.0.duration_since(f.0) < Duration::from_secs(1))
                    .count();
                best = best.max(n);
            }
            println!("[moving] busiest second: {best} frames");
        }
        running.store(false, Ordering::Relaxed);
        driver.join().unwrap();
        capture.stop();
    }
}
