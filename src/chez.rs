// chun-bru
//! The Chez runtime linked into chun: boot files embedded at compile time and
//! started in-process. Chez can be started once per process.

use std::ffi::{CString, c_char, c_int, c_void};

pub const CHEZ_VERSION: &str = env!("CHUN_CHEZ_VERSION");
pub const CHEZ_MACHINE: &str = env!("CHUN_CHEZ_MACHINE");

static PETITE_BOOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/petite.boot"));
static SCHEME_BOOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/scheme.boot"));
static DRIVER_BOOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/driver.boot"));
static CA_BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ca-bundle.pem"));

unsafe extern "C" {
    fn chun_register_native();
    fn chun_set_ca_bundle(bytes: *const u8, len: usize);
    fn Sscheme_init(abnormal_exit: Option<extern "C" fn()>);
    fn Sregister_boot_file_bytes(name: *const c_char, data: *mut c_void, len: isize);
    fn Sbuild_heap(exec: *const c_char, custom_init: Option<extern "C" fn()>);
    fn Sscheme_start(argc: c_int, argv: *const *const c_char) -> c_int;
}

extern "C" fn register_native() {
    unsafe { chun_register_native() }
}

/// Boots Chez with chun's driver and runs `args` through it (see
/// runtime/driver.ss for the protocol). Returns the Scheme exit status.
pub fn run_driver(args: &[String]) -> i32 {
    let mut argv: Vec<CString> = vec![CString::new("chun").unwrap()];
    // chun-01y: this process's id names the driver's temporary object files
    let mut args = args.to_vec();
    if !args.is_empty() {
        args.splice(
            1..1,
            ["--opt".into(), "pid".into(), std::process::id().to_string()],
        );
    }
    for a in &args {
        argv.push(CString::new(a.as_bytes()).unwrap_or_else(|_| {
            crate::fail(&format!("argument contains a NUL byte: {a:?}"), None)
        }));
    }
    let ptrs: Vec<*const c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    unsafe {
        chun_set_ca_bundle(CA_BUNDLE.as_ptr(), CA_BUNDLE.len());
        Sscheme_init(None);
        for (name, bytes) in [
            ("petite", PETITE_BOOT),
            ("scheme", SCHEME_BOOT),
            ("chun-driver", DRIVER_BOOT),
        ] {
            let n = CString::new(name).unwrap();
            // Chez only reads boot bytes; the cast to *mut is an API artifact.
            Sregister_boot_file_bytes(
                n.as_ptr(),
                bytes.as_ptr() as *mut c_void,
                bytes.len() as isize,
            );
        }
        Sbuild_heap(std::ptr::null(), Some(register_native));
        Sscheme_start(ptrs.len() as c_int, ptrs.as_ptr())
    }
}
