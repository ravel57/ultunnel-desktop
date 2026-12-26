use std::ffi::{CStr, CString};
use std::path::Path;

extern "C" {
	fn smjobbless_install(label: *const i8, error_out: *mut *mut i8) -> i32;

	fn smhelper_start_singbox(
		label: *const i8,
		singbox_path: *const i8,
		config_path: *const i8,
		args_json: *const i8,
		error_out: *mut *mut i8,
	) -> i32;

	fn smhelper_stop_singbox(label: *const i8, error_out: *mut *mut i8) -> i32;

	fn smhelper_ping(label: *const i8, error_out: *mut *mut i8) -> i32;

	fn smhelper_set_system_dns(label: *const i8, servers: *const i8, error_out: *mut *mut i8) -> i32;

	fn smhelper_restore_system_dns(label: *const i8, error_out: *mut *mut i8) -> i32;

	fn smhelper_free(p: *mut core::ffi::c_void);

	fn smhelper_set_autostart(
		label: *const i8,
		enabled: i32,
		app_path: *const i8,
		uid: i32,
		error_out: *mut *mut i8,
	) -> i32;

	fn smappservice_is_available() -> i32;
	fn smappservice_status() -> i32;
	fn smappservice_set_enabled(enabled: i32, error_out: *mut *mut i8) -> i32;
}

fn take_err(ptr: *mut i8) -> Option<String> {
	if ptr.is_null() {
		return None;
	}
	unsafe {
		let s = CStr::from_ptr(ptr).to_string_lossy().to_string();
		smhelper_free(ptr as *mut _);
		Some(s)
	}
}

pub fn install_helper(label: &str) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let mut err: *mut i8 = core::ptr::null_mut();

	let ok = unsafe { smjobbless_install(c_label.as_ptr(), &mut err) } != 0;
	if ok {
		tracing::info!("SMJobBless: helper {} установлен", label);
		Ok(())
	} else {
		let msg = take_err(err).unwrap_or_else(|| "SMJobBless failed (no error)".to_string());
		tracing::error!("SMJobBless: установка helper {} не удалась: {}", label, msg);
		Err(msg)
	}
}

pub fn helper_start_singbox(label: &str, singbox_path: &Path, config_path: &Path, args: &[String]) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let c_sing = CString::new(singbox_path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
	let c_cfg = CString::new(config_path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;

	let args_json = serde_json::to_string(args).map_err(|e| e.to_string())?;
	let c_args = CString::new(args_json).map_err(|e| e.to_string())?;

	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe {
		smhelper_start_singbox(
			c_label.as_ptr(),
			c_sing.as_ptr(),
			c_cfg.as_ptr(),
			c_args.as_ptr(),
			&mut err,
		)
	} != 0;

	if ok {
		tracing::info!("Helper: startSingBox выполнен успешно");
		Ok(())
	} else {
		let msg = take_err(err).unwrap_or_else(|| "helper startSingBox failed (no error)".to_string());
		tracing::error!("Helper: startSingBox вернул ошибку: {}", msg);
		Err(msg)
	}
}

pub fn helper_ping(label: &str) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe { smhelper_ping(c_label.as_ptr(), &mut err) } != 0;
	if ok {
		Ok(())
	} else {
		Err(take_err(err).unwrap_or_else(|| "helper ping failed (no error)".to_string()))
	}
}

/// Ставит системный DNS всех сетевых сервисов (helper сохраняет прежний).
pub fn helper_set_system_dns(label: &str, servers: &[String]) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let c_servers = CString::new(servers.join(",")).map_err(|e| e.to_string())?;
	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe { smhelper_set_system_dns(c_label.as_ptr(), c_servers.as_ptr(), &mut err) } != 0;
	if ok {
		Ok(())
	} else {
		Err(take_err(err).unwrap_or_else(|| "helper setSystemDns failed (no error)".to_string()))
	}
}

/// Возвращает системный DNS, сохранённый helper'ом при `helper_set_system_dns`.
pub fn helper_restore_system_dns(label: &str) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe { smhelper_restore_system_dns(c_label.as_ptr(), &mut err) } != 0;
	if ok {
		Ok(())
	} else {
		Err(take_err(err).unwrap_or_else(|| "helper restoreSystemDns failed (no error)".to_string()))
	}
}

pub fn helper_stop_singbox(label: &str) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe { smhelper_stop_singbox(c_label.as_ptr(), &mut err) } != 0;

	if ok {
		tracing::info!("Helper: stopSingBox выполнен успешно");
		Ok(())
	} else {
		let msg = take_err(err).unwrap_or_else(|| "helper stopSingBox failed (no error)".to_string());
		tracing::error!("Helper: stopSingBox вернул ошибку: {}", msg);
		Err(msg)
	}
}

pub fn helper_set_autostart(label: &str, enabled: bool, app_path: &Path, uid: i32) -> Result<(), String> {
	let c_label = CString::new(label).map_err(|e| e.to_string())?;
	let c_app = CString::new(app_path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;

	let mut err: *mut i8 = core::ptr::null_mut();
	let ok = unsafe {
		smhelper_set_autostart(
			c_label.as_ptr(),
			if enabled { 1 } else { 0 },
			c_app.as_ptr(),
			uid,
			&mut err,
		)
	} != 0;

	if ok {
		tracing::info!("Helper: setAutostart({}) выполнен успешно", enabled);
		Ok(())
	} else {
		let msg = take_err(err).unwrap_or_else(|| "helper setAutostart failed (no error)".to_string());
		tracing::error!("Helper: setAutostart({}) вернул ошибку: {}", enabled, msg);
		Err(msg)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmAppServiceStatus {
	Unavailable,
	NotRegistered,
	Enabled,
	RequiresApproval,
	NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmAppServiceApplyOutcome {
	Applied,
	RequiresApproval,
}

pub fn smappservice_available() -> bool {
	unsafe { smappservice_is_available() != 0 }
}

pub fn smappservice_current_status() -> SmAppServiceStatus {
	match unsafe { smappservice_status() } {
		0 => SmAppServiceStatus::NotRegistered,
		1 => SmAppServiceStatus::Enabled,
		2 => SmAppServiceStatus::RequiresApproval,
		3 => SmAppServiceStatus::NotFound,
		_ => SmAppServiceStatus::Unavailable,
	}
}

pub fn smappservice_set_autostart(enabled: bool) -> Result<SmAppServiceApplyOutcome, String> {
	let mut err: *mut i8 = core::ptr::null_mut();
	let rc = unsafe { smappservice_set_enabled(if enabled { 1 } else { 0 }, &mut err) };
	match rc {
		1 => {
			let _ = take_err(err);
			tracing::info!("SMAppService: автозапуск {}", if enabled { "включён" } else { "выключен" });
			Ok(SmAppServiceApplyOutcome::Applied)
		}
		2 => {
			let _ = take_err(err);
			tracing::warn!("SMAppService: требуется подтверждение пользователя в System Settings -> Login Items");
			Ok(SmAppServiceApplyOutcome::RequiresApproval)
		}
		_ => {
			let msg = take_err(err).unwrap_or_else(|| "SMAppService failed (no error)".to_string());
			tracing::warn!("SMAppService: set_enabled({}) вернул ошибку: {}", enabled, msg);
			Err(msg)
		}
	}
}
