//! Running a few commands as the administrator, after the system's own dialog allows it. nir never
//! sees the password.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::BorrowedFd;
use std::ptr;

/// Shown by the system in its dialog.
const REASON: &str = "nir needs administrator access to move protected apps to the Trash.\n";

/// What runs as the administrator: it reads a count and that many arguments, one in each line, and
/// writes the exit code and the first line of the output. It ends when nir lets go of it. It is
/// given as an argument because nobody can change it there, unlike a file.
const SCRIPT: &str = r#"
echo ready
while IFS= read -r count; do
  set --
  while [ $# -lt "$count" ]; do
    IFS= read -r arg || exit
    set -- "$@" "$arg"
  done
  case "$1" in
    /bin/mkdir | /bin/chmod | /bin/mv | /bin/rm | /bin/rmdir | /usr/sbin/chown | \
      /usr/bin/mktemp | /usr/bin/du)
      out=$("$@" < /dev/null 2> /dev/null)
      code=$? ;;
    *) out='' code=126 ;;
  esac
  printf '%s\n' "$code"
  printf '%s\n' "$out" | /usr/bin/head -n 1
done
"#;

/// Holds the permission. It ends when this is dropped.
pub struct Administrator {
  _authorization: Authorization,
  pipe: BufReader<File>,
}

impl Administrator {
  /// Shows the system's dialog and waits for it. `None` when the person refuses.
  pub fn ask() -> io::Result<Option<Self>> {
    let mut authorization = Authorization(ptr::null());
    // SAFETY: the function takes null for no rights, and writes to a valid pointer.
    let status = unsafe { AuthorizationCreate(ptr::null(), ptr::null(), 0, &mut authorization.0) };
    check(status)?;
    let mut right = Item {
      name: EXECUTE.as_ptr(),
      length: 0,
      value: ptr::null(),
      flags: 0,
    };
    let mut prompt = Item {
      name: c"prompt".as_ptr(),
      length: REASON.len(),
      value: REASON.as_ptr().cast(),
      flags: 0,
    };
    let rights = Items {
      count: 1,
      items: &mut right,
    };
    let environment = Items {
      count: 1,
      items: &mut prompt,
    };
    // SAFETY: both sets and all they point to outlive the call.
    let status = unsafe {
      AuthorizationCopyRights(
        authorization.0,
        &rights,
        &environment,
        INTERACT | EXTEND | PREAUTHORIZE,
        ptr::null_mut(),
      )
    };
    if status == CANCELED || status == DENIED {
      return Ok(None);
    }
    check(status)?;
    let script = std::ffi::CString::new(SCRIPT).expect("the script has no zeros");
    // Nothing of nir's environment gets there.
    let args = [
      c"-i".as_ptr(),
      c"PATH=/usr/bin:/bin:/usr/sbin:/sbin".as_ptr(),
      c"/bin/sh".as_ptr(),
      c"-p".as_ptr(),
      c"-c".as_ptr(),
      script.as_ptr(),
      ptr::null(),
    ];
    let mut stream = ptr::null_mut();
    // SAFETY: the arguments end in null and outlive the call, and `stream` can be written.
    let status = unsafe {
      AuthorizationExecuteWithPrivileges(
        authorization.0,
        c"/usr/bin/env".as_ptr(),
        0,
        args.as_ptr(),
        &mut stream,
      )
    };
    check(status)?;
    // A copy that programs started by nir don't inherit.
    // SAFETY: the call above went well, so the stream is open, and it is closed once, here.
    let pipe = unsafe {
      let copy = BorrowedFd::borrow_raw(fileno(stream)).try_clone_to_owned();
      fclose(stream);
      File::from(copy?)
    };
    let mut this = Self {
      _authorization: authorization,
      pipe: BufReader::new(pipe),
    };
    if this.line()? != "ready" {
      return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(this))
  }

  /// Runs a program by its full path. Returns its exit code and the first line it printed.
  pub fn run(&mut self, command: &[&str]) -> io::Result<(i32, String)> {
    if command.iter().any(|arg| arg.contains(['\n', '\0'])) {
      return Err(io::ErrorKind::InvalidInput.into());
    }
    let request = format!("{}\n{}\n", command.len(), command.join("\n"));
    self.pipe.get_mut().write_all(request.as_bytes())?;
    let code = self.line()?;
    let code = code.parse().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok((code, self.line()?))
  }

  fn line(&mut self) -> io::Result<String> {
    let mut line = String::new();
    if self.pipe.read_line(&mut line)? == 0 {
      return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(line.trim_end_matches('\n').to_owned())
  }
}

struct Authorization(*const c_void);

// SAFETY: it is a handle that any thread may use, and only one has it at a time.
unsafe impl Send for Authorization {}

impl Drop for Authorization {
  fn drop(&mut self) {
    if !self.0.is_null() {
      // SAFETY: the handle came from `AuthorizationCreate` and is freed only here.
      unsafe { AuthorizationFree(self.0, DESTROY) };
    }
  }
}

fn check(status: i32) -> io::Result<()> {
  if status == 0 {
    return Ok(());
  }
  Err(io::Error::other(format!("authorization error {status}")))
}

const EXECUTE: &CStr = c"system.privilege.admin";
const INTERACT: u32 = 1;
const EXTEND: u32 = 1 << 1;
const DESTROY: u32 = 1 << 3;
const PREAUTHORIZE: u32 = 1 << 4;
const DENIED: i32 = -60005;
const CANCELED: i32 = -60006;

#[repr(C)]
struct Item {
  name: *const c_char,
  length: usize,
  value: *const c_void,
  flags: u32,
}

#[repr(C)]
struct Items {
  count: u32,
  items: *mut Item,
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
  fn AuthorizationCreate(
    rights: *const Items,
    environment: *const Items,
    flags: u32,
    authorization: *mut *const c_void,
  ) -> i32;
  fn AuthorizationCopyRights(
    authorization: *const c_void,
    rights: *const Items,
    environment: *const Items,
    flags: u32,
    authorized: *mut *mut Items,
  ) -> i32;
  // Deprecated, but the only way that needs no helper installed by a signed app.
  fn AuthorizationExecuteWithPrivileges(
    authorization: *const c_void,
    program: *const c_char,
    options: u32,
    arguments: *const *const c_char,
    pipe: *mut *mut c_void,
  ) -> i32;
  fn AuthorizationFree(authorization: *const c_void, flags: u32) -> i32;
}

unsafe extern "C" {
  fn fileno(stream: *mut c_void) -> c_int;
  fn fclose(stream: *mut c_void) -> c_int;
}
