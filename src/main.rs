#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod core;

use crate::core::{
    build_standalone_exe, export_printer_package, extract_embedded_bundle, get_config_path,
    get_inf_driver_options, has_embedded_bundle, install_single_printer, is_administrator,
    is_valid_ipv4, load_config_from, relaunch_as_admin, save_config_to, suggest_exe_filename,
    AppConfig, DriverOption, PrinterItem,
};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetDC, GetDeviceCaps, GetSysColor, GetSysColorBrush,
    InvalidateRect, ReleaseDC, SetBkColor, SetBkMode, COLOR_BTNFACE, COLOR_WINDOW,
    DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HBRUSH, HFONT, LOGPIXELSY, OPAQUE,
};
use windows_sys::Win32::System::Console::{AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, EM_REPLACESEL, EM_SETSEL, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    IsDialogMessageW, LoadCursorW, LoadImageW, MessageBoxW, MoveWindow, PostMessageW, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetProcessDPIAware, SetWindowLongPtrW, SetWindowTextW,
    ShowWindow, TranslateMessage, BS_DEFPUSHBUTTON, BS_GROUPBOX, BS_PUSHBUTTON, CBN_SELCHANGE,
    CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CS_HREDRAW,
    CS_VREDRAW, EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY,
    GWLP_USERDATA, ICON_BIG, ICON_SMALL, IDC_ARROW, IMAGE_ICON, LBS_EXTENDEDSEL,
    LBS_NOINTEGRALHEIGHT, LB_ADDSTRING, LB_GETCOUNT, LB_GETSELITEMS, LB_RESETCONTENT,
    LR_DEFAULTCOLOR, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MINMAXINFO, MSG,
    SW_SHOW, WM_APP, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_GETMINMAXINFO, WM_SETFONT, WM_SETICON, WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS,
    WS_EX_CLIENTEDGE, WS_HSCROLL, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const ID_GRP_CONFIG: i32 = 101;
const ID_TXT_IP: i32 = 102;
const ID_TXT_NAME: i32 = 103;
const ID_TXT_FOLDER: i32 = 104;
const ID_BTN_BROWSE: i32 = 105;
const ID_CMB_DRIVER: i32 = 106;
const ID_LBL_DRV_STATUS: i32 = 107;
const ID_BTN_ADD: i32 = 108;

const ID_GRP_QUEUE: i32 = 201;
const ID_LST_QUEUE: i32 = 202;
const ID_BTN_REMOVE: i32 = 203;
const ID_BTN_CLEAR: i32 = 204;
const ID_BTN_INSTALL_SEL: i32 = 205;
const ID_BTN_INSTALL_ALL: i32 = 206;
const ID_BTN_EXPORT: i32 = 207;
const ID_BTN_EXPORT_EXE: i32 = 208;

const ID_GRP_LOG: i32 = 301;
const ID_TXT_LOG: i32 = 302;

const WM_APP_LOG: u32 = WM_APP + 1;
const WM_APP_DONE: u32 = WM_APP + 2;
const WM_APP_EXPORT_DONE: u32 = WM_APP + 3;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn set_window_text(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    unsafe {
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

fn show_msg(hwnd: HWND, msg: &str, title: &str, flags: u32) {
    let wm = to_wide(msg);
    let wt = to_wide(title);
    unsafe {
        MessageBoxW(hwnd, wm.as_ptr(), wt.as_ptr(), flags);
    }
}

struct AppState {
    hwnd: HWND,
    dpi: i32,
    font_ui: HFONT,
    font_mono: HFONT,

    // Controls
    grp_config: HWND,
    lbl_ip: HWND,
    txt_ip: HWND,
    lbl_name: HWND,
    txt_name: HWND,
    lbl_folder: HWND,
    txt_folder: HWND,
    btn_browse: HWND,
    lbl_driver: HWND,
    cmb_driver: HWND,
    lbl_drv_status: HWND,
    btn_add: HWND,

    grp_queue: HWND,
    lst_queue: HWND,
    btn_remove: HWND,
    btn_clear: HWND,
    btn_install_sel: HWND,
    btn_install_all: HWND,
    btn_export: HWND,
    btn_export_exe: HWND,

    grp_log: HWND,
    txt_log: HWND,

    // Data
    loaded_drivers: Vec<DriverOption>,
    queue: Vec<PrinterItem>,
    config_path: PathBuf,
    is_loading: bool,
    is_installing: bool,
}

impl AppState {
    fn s(&self, px: i32) -> i32 {
        (px * self.dpi + 48) / 96
    }

    fn append_log(&self, line: &str) {
        let formatted = format!("{line}\r\n");
        let w = to_wide(&formatted);
        unsafe {
            let len = GetWindowTextLengthW(self.txt_log);
            SendMessageW(self.txt_log, EM_SETSEL, len as WPARAM, len as LPARAM);
            SendMessageW(self.txt_log, EM_REPLACESEL, 0, w.as_ptr() as LPARAM);
        }
    }

    fn save_realtime(&self) {
        if self.is_loading {
            return;
        }
        let sel_idx = unsafe { SendMessageW(self.cmb_driver, CB_GETCURSEL, 0, 0) };
        let selected_driver_name = if sel_idx >= 0 {
            self.loaded_drivers
                .get(sel_idx as usize)
                .map(|d| d.driver_name.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };

        let cfg = AppConfig {
            ip_input: get_window_text(self.txt_ip),
            name_input: get_window_text(self.txt_name),
            folder_input: get_window_text(self.txt_folder),
            selected_driver_name,
            queue: self.queue.clone(),
        };
        if let Err(e) = save_config_to(&self.config_path, &cfg) {
            self.append_log(&format!("WARN: Could not save config: {e}"));
        }
    }

    fn refresh_queue_listbox(&self) {
        unsafe {
            SendMessageW(self.lst_queue, LB_RESETCONTENT, 0, 0);
            for p in &self.queue {
                let row = format!(
                    "[{}] {}  -->  {} ({})",
                    p.ip, p.display_name, p.driver_name, p.inf_file_name
                );
                let w = to_wide(&row);
                SendMessageW(self.lst_queue, LB_ADDSTRING, 0, w.as_ptr() as LPARAM);
            }
        }
    }

    fn load_drivers_from(&mut self, folder: PathBuf, preferred_driver: Option<&str>) {
        set_window_text(self.txt_folder, &folder.display().to_string());
        unsafe {
            SendMessageW(self.cmb_driver, CB_RESETCONTENT, 0, 0);
        }
        self.loaded_drivers.clear();

        match get_inf_driver_options(&folder) {
            Ok(opts) => {
                let count = opts.len();
                let mut select_idx: i32 = if count > 0 { 0 } else { -1 };
                for (i, drv) in opts.iter().enumerate() {
                    let w = to_wide(&drv.display_text);
                    unsafe {
                        SendMessageW(self.cmb_driver, CB_ADDSTRING, 0, w.as_ptr() as LPARAM);
                    }
                    if let Some(pref) = preferred_driver {
                        if !pref.is_empty() && drv.driver_name.eq_ignore_ascii_case(pref) {
                            select_idx = i as i32;
                        }
                    }
                }
                self.loaded_drivers = opts;
                if select_idx >= 0 {
                    unsafe {
                        SendMessageW(self.cmb_driver, CB_SETCURSEL, select_idx as WPARAM, 0);
                    }
                    set_window_text(
                        self.lbl_drv_status,
                        &format!("Loaded {count} driver option(s) from .inf files."),
                    );
                    self.append_log(&format!(
                        "Loaded {count} driver option(s) from '{}'.",
                        folder.display()
                    ));
                } else {
                    set_window_text(
                        self.lbl_drv_status,
                        "No .inf driver files found in selected folder.",
                    );
                    self.append_log(&format!("No .inf files found in '{}'.", folder.display()));
                }
            }
            Err(e) => {
                set_window_text(self.lbl_drv_status, &format!("Failed to load .inf: {e}"));
                self.append_log(&format!("ERROR loading drivers: {e}"));
            }
        }
        self.save_realtime();
    }

    fn restore_config(&mut self) {
        self.is_loading = true;
        let cfg = load_config_from(&self.config_path);
        set_window_text(self.txt_ip, &cfg.ip_input);
        set_window_text(self.txt_name, &cfg.name_input);
        self.queue = cfg.queue;
        self.refresh_queue_listbox();

        if !cfg.folder_input.trim().is_empty() {
            let folder = PathBuf::from(&cfg.folder_input);
            if folder.is_dir() {
                self.load_drivers_from(folder, Some(&cfg.selected_driver_name));
            } else {
                set_window_text(self.txt_folder, &cfg.folder_input);
            }
        }
        if !self.queue.is_empty() || !cfg.ip_input.is_empty() || !cfg.name_input.is_empty() {
            self.append_log(&format!(
                "Restored session from '{}'.",
                self.config_path.display()
            ));
        }
        self.is_loading = false;
    }

    fn on_add_printer(&mut self) {
        let ip = get_window_text(self.txt_ip).trim().to_string();
        let name = get_window_text(self.txt_name).trim().to_string();

        if !is_valid_ipv4(&ip) {
            show_msg(
                self.hwnd,
                "Please enter a valid IPv4 address (e.g. 192.168.1.50).",
                "Validation",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        if name.is_empty() {
            show_msg(
                self.hwnd,
                "Please enter a printer display name.",
                "Validation",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        let sel = unsafe { SendMessageW(self.cmb_driver, CB_GETCURSEL, 0, 0) };
        let Some(drv) = (if sel >= 0 {
            self.loaded_drivers.get(sel as usize)
        } else {
            None
        }) else {
            show_msg(
                self.hwnd,
                "Please select a driver folder and choose a driver option.",
                "Validation",
                MB_OK | MB_ICONWARNING,
            );
            return;
        };

        let item = PrinterItem {
            ip: ip.clone(),
            display_name: name.clone(),
            driver_name: drv.driver_name.clone(),
            driver_version: drv.driver_version.clone(),
            inf_path: drv.inf_path.clone(),
            inf_file_name: drv.inf_file_name.clone(),
            folder_path: drv.folder_path.clone(),
        };
        self.queue.push(item);
        self.refresh_queue_listbox();
        self.append_log(&format!("Added to queue: [{ip}] {name} ({})", drv.driver_name));

        self.is_loading = true;
        set_window_text(self.txt_ip, "");
        set_window_text(self.txt_name, "");
        self.is_loading = false;
        self.save_realtime();
    }

    fn on_remove_selected(&mut self) {
        unsafe {
            let count = SendMessageW(self.lst_queue, LB_GETCOUNT, 0, 0) as usize;
            if count == 0 {
                return;
            }
            let mut indices = vec![0i32; count];
            let sel_count = SendMessageW(
                self.lst_queue,
                LB_GETSELITEMS,
                count as WPARAM,
                indices.as_mut_ptr() as LPARAM,
            );
            if sel_count <= 0 {
                return;
            }
            indices.truncate(sel_count as usize);
            indices.sort_unstable_by(|a, b| b.cmp(a));
            for idx in indices {
                let rem = self.queue.remove(idx as usize);
                self.append_log(&format!(
                    "Removed from queue: [{}] {}",
                    rem.ip, rem.display_name
                ));
            }
            self.refresh_queue_listbox();
            self.save_realtime();
        }
    }

    fn on_clear_all(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        self.queue.clear();
        self.refresh_queue_listbox();
        self.append_log("Cleared printer queue.");
        self.save_realtime();
    }

    fn set_buttons_enabled(&self, enabled: bool) {
        let flag = if enabled { 1 } else { 0 };
        unsafe {
            EnableWindow(self.btn_browse, flag);
            EnableWindow(self.btn_add, flag);
            EnableWindow(self.btn_remove, flag);
            EnableWindow(self.btn_clear, flag);
            EnableWindow(self.btn_install_sel, flag);
            EnableWindow(self.btn_install_all, flag);
            EnableWindow(self.btn_export, flag);
            EnableWindow(self.btn_export_exe, flag);
        }
    }

    fn post_log(hwnd_raw: isize, msg: String) {
        let boxed = Box::into_raw(Box::new(msg));
        let ok = unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_LOG, 0, boxed as LPARAM) };
        if ok == 0 {
            unsafe {
                let _ = Box::from_raw(boxed);
            }
        }
    }

    fn start_install(&mut self, items: Vec<PrinterItem>) {
        if items.is_empty() {
            show_msg(
                self.hwnd,
                "No printers selected to install.",
                "Printer Installer",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        }
        if self.is_installing {
            return;
        }
        self.is_installing = true;
        self.set_buttons_enabled(false);

        let hwnd_raw = self.hwnd as isize;
        thread::spawn(move || {
            let mut ok = 0usize;
            let mut fail = 0usize;
            for item in items {
                let mut emit = |m: &str| {
                    Self::post_log(hwnd_raw, m.to_string());
                };
                match install_single_printer(&item, &mut emit, false) {
                    Ok(()) => ok += 1,
                    Err(e) => {
                        Self::post_log(hwnd_raw, format!("ERROR ({}): {e}", item.display_name));
                        fail += 1;
                    }
                }
            }
            unsafe {
                PostMessageW(hwnd_raw as HWND, WM_APP_DONE, ok as WPARAM, fail as LPARAM);
            }
        });
    }

    fn on_install_selected(&mut self) {
        unsafe {
            let count = SendMessageW(self.lst_queue, LB_GETCOUNT, 0, 0) as usize;
            if count == 0 {
                show_msg(
                    self.hwnd,
                    "Queue is empty.",
                    "Printer Installer",
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            let mut indices = vec![0i32; count];
            let sel_count = SendMessageW(
                self.lst_queue,
                LB_GETSELITEMS,
                count as WPARAM,
                indices.as_mut_ptr() as LPARAM,
            );
            if sel_count <= 0 {
                show_msg(
                    self.hwnd,
                    "No printers selected to install.",
                    "Printer Installer",
                    MB_OK | MB_ICONINFORMATION,
                );
                return;
            }
            indices.truncate(sel_count as usize);
            let selected: Vec<PrinterItem> = indices
                .into_iter()
                .filter_map(|i| self.queue.get(i as usize).cloned())
                .collect();
            self.start_install(selected);
        }
    }

    fn pick_folder_modal(&self, title: &str) -> Option<PathBuf> {
        unsafe {
            EnableWindow(self.hwnd, 0);
        }
        let res = rfd::FileDialog::new().set_title(title).pick_folder();
        unsafe {
            EnableWindow(self.hwnd, 1);
        }
        res
    }

    fn on_export(&self) {
        if self.queue.is_empty() {
            show_msg(
                self.hwnd,
                "Add at least one printer before exporting.",
                "Export",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        if let Some(out_dir) =
            self.pick_folder_modal("Select destination folder for portable installer package")
        {
            match export_printer_package(&self.queue, &out_dir) {
                Ok(res) => {
                    self.append_log(&format!(
                        "Exported {} printer(s) to '{}'.",
                        res.printer_count,
                        res.output_dir.display()
                    ));
                    self.append_log(&format!("Run '{}' on target machines.", res.cmd_path.display()));
                    show_msg(
                        self.hwnd,
                        &format!(
                            "Export complete!\n\nFolder: {}\nFiles: install-printers.cmd, install-printers.ps1, drivers\\",
                            res.output_dir.display()
                        ),
                        "Export Successful",
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    self.append_log(&format!("ERROR exporting package: {e}"));
                    show_msg(
                        self.hwnd,
                        &format!("Export failed: {e}"),
                        "Export Error",
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
    }

    fn on_export_exe(&mut self) {
        if self.queue.is_empty() {
            show_msg(
                self.hwnd,
                "Add at least one printer before building a standalone .exe.",
                "Export EXE",
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        if self.is_installing {
            return;
        }

        let default_name = suggest_exe_filename(&self.queue);
        unsafe {
            EnableWindow(self.hwnd, 0);
        }
        let picked = rfd::FileDialog::new()
            .set_title("Save standalone auto-installer executable")
            .add_filter("Windows Executable", &["exe"])
            .set_file_name(&default_name)
            .save_file();
        unsafe {
            EnableWindow(self.hwnd, 1);
        }

        let Some(mut out_exe) = picked else {
            return;
        };
        if out_exe
            .extension()
            .and_then(|e| e.to_str())
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("exe"))
        {
            out_exe.set_extension("exe");
        }

        self.is_installing = true;
        self.set_buttons_enabled(false);
        self.append_log(&format!(
            "Building standalone executable '{}' (compressing drivers)...",
            out_exe.display()
        ));

        let printers = self.queue.clone();
        let hwnd_raw = self.hwnd as isize;
        thread::spawn(move || {
            let result = build_standalone_exe(&printers, &out_exe).map(|count| {
                let size_bytes = fs::metadata(&out_exe).map(|m| m.len()).unwrap_or(0);
                (count, out_exe.display().to_string(), size_bytes)
            });
            let boxed = Box::into_raw(Box::new(result));
            let ok = unsafe { PostMessageW(hwnd_raw as HWND, WM_APP_EXPORT_DONE, 0, boxed as LPARAM) };
            if ok == 0 {
                unsafe {
                    let _ = Box::from_raw(boxed);
                }
            }
        });
    }

    fn layout(&self, width: i32, height: i32) {
        let m = self.s(12);
        let pad = self.s(12);
        let w = (width - 2 * m).max(self.s(400));

        // Group 1: Config
        let g1_h = self.s(168);
        let g1_y = m;
        unsafe {
            MoveWindow(self.grp_config, m, g1_y, w, g1_h, 1);

            let row1_y = g1_y + self.s(26);
            let lbl_w = self.s(92);
            let half_w = (w - 2 * pad - self.s(16)) / 2;
            let ip_w = (half_w - lbl_w).max(self.s(120));
            MoveWindow(self.lbl_ip, m + pad, row1_y + self.s(3), lbl_w, self.s(20), 1);
            MoveWindow(self.txt_ip, m + pad + lbl_w, row1_y, ip_w, self.s(23), 1);

            let col2_x = m + pad + half_w + self.s(16);
            let name_w = (w - 2 * pad - (col2_x - (m + pad)) - lbl_w).max(self.s(120));
            MoveWindow(self.lbl_name, col2_x, row1_y + self.s(3), lbl_w, self.s(20), 1);
            MoveWindow(self.txt_name, col2_x + lbl_w, row1_y, name_w, self.s(23), 1);

            let row2_y = row1_y + self.s(32);
            let btn_bw = self.s(92);
            let folder_w = (w - 2 * pad - lbl_w - btn_bw - self.s(8)).max(self.s(150));
            MoveWindow(self.lbl_folder, m + pad, row2_y + self.s(3), lbl_w, self.s(20), 1);
            MoveWindow(self.txt_folder, m + pad + lbl_w, row2_y, folder_w, self.s(23), 1);
            MoveWindow(
                self.btn_browse,
                m + pad + lbl_w + folder_w + self.s(8),
                row2_y - self.s(1),
                btn_bw,
                self.s(25),
                1,
            );

            let row3_y = row2_y + self.s(32);
            let cmb_w = (w - 2 * pad - lbl_w).max(self.s(200));
            MoveWindow(self.lbl_driver, m + pad, row3_y + self.s(3), lbl_w, self.s(20), 1);
            MoveWindow(self.cmb_driver, m + pad + lbl_w, row3_y, cmb_w, self.s(220), 1);

            let row4_y = row3_y + self.s(34);
            let add_w = self.s(115);
            let status_w = (w - 2 * pad - lbl_w - add_w - self.s(8)).max(self.s(120));
            MoveWindow(self.lbl_drv_status, m + pad + lbl_w, row4_y + self.s(4), status_w, self.s(20), 1);
            MoveWindow(
                self.btn_add,
                m + w - pad - add_w,
                row4_y,
                add_w,
                self.s(28),
                1,
            );

            // Group 2: Queue
            let g2_y = g1_y + g1_h + self.s(10);
            let g2_h = self.s(198);
            MoveWindow(self.grp_queue, m, g2_y, w, g2_h, 1);

            let lst_y = g2_y + self.s(24);
            let lst_h = self.s(126);
            MoveWindow(self.lst_queue, m + pad, lst_y, w - 2 * pad, lst_h, 1);

            let btn_y = lst_y + lst_h + self.s(8);
            let btn_h = self.s(28);
            let w_rem = self.s(106);
            let w_clr = self.s(74);
            MoveWindow(self.btn_remove, m + pad, btn_y, w_rem, btn_h, 1);
            MoveWindow(self.btn_clear, m + pad + w_rem + self.s(6), btn_y, w_clr, btn_h, 1);

            let w_exe = self.s(104);
            let w_exp = self.s(124);
            let w_all = self.s(84);
            let w_sel = self.s(102);
            let right_edge = m + w - pad;
            MoveWindow(self.btn_export_exe, right_edge - w_exe, btn_y, w_exe, btn_h, 1);
            MoveWindow(
                self.btn_export,
                right_edge - w_exe - self.s(6) - w_exp,
                btn_y,
                w_exp,
                btn_h,
                1,
            );
            MoveWindow(
                self.btn_install_all,
                right_edge - w_exe - self.s(6) - w_exp - self.s(6) - w_all,
                btn_y,
                w_all,
                btn_h,
                1,
            );
            MoveWindow(
                self.btn_install_sel,
                right_edge - w_exe - self.s(6) - w_exp - self.s(6) - w_all - self.s(6) - w_sel,
                btn_y,
                w_sel,
                btn_h,
                1,
            );

            // Group 3: Log
            let g3_y = g2_y + g2_h + self.s(10);
            let g3_h = (height - g3_y - m).max(self.s(100));
            MoveWindow(self.grp_log, m, g3_y, w, g3_h, 1);
            MoveWindow(
                self.txt_log,
                m + pad,
                g3_y + self.s(24),
                w - 2 * pad,
                (g3_h - self.s(36)).max(self.s(50)),
                1,
            );
        }
    }
}

unsafe fn create_ctrl(
    h_inst: HINSTANCE,
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    id: i32,
    font: HFONT,
) -> HWND {
    let wc = to_wide(class);
    let wt = to_wide(text);
    let hwnd = CreateWindowExW(
        ex_style,
        wc.as_ptr(),
        wt.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style,
        0,
        0,
        10,
        10,
        parent,
        id as isize as _,
        h_inst,
        null(),
    );
    if !hwnd.is_null() && !font.is_null() {
        SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
    }
    hwnd
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let h_inst = GetModuleHandleW(null());
        let hdc = GetDC(hwnd);
        let dpi = if !hdc.is_null() {
            let d = GetDeviceCaps(hdc, LOGPIXELSY as i32);
            ReleaseDC(hwnd, hdc);
            if d > 0 { d } else { 96 }
        } else {
            96
        };

        let ui_h = -((9 * dpi + 36) / 72);
        let segoe = to_wide("Segoe UI");
        let consolas = to_wide("Consolas");
        let font_ui = CreateFontW(
            ui_h, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 0,
            (DEFAULT_PITCH | FF_DONTCARE) as u32, segoe.as_ptr(),
        );
        let font_mono = CreateFontW(
            ui_h, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, 0,
            (DEFAULT_PITCH | FF_DONTCARE) as u32, consolas.as_ptr(),
        );

        let lbl_ip = create_ctrl(h_inst, hwnd, "STATIC", "IP Address:", 0, 0, 0, font_ui);
        let txt_ip = create_ctrl(h_inst, hwnd, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_TXT_IP, font_ui);
        let lbl_name = create_ctrl(h_inst, hwnd, "STATIC", "Display Name:", 0, 0, 0, font_ui);
        let txt_name = create_ctrl(h_inst, hwnd, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_TXT_NAME, font_ui);
        let lbl_folder = create_ctrl(h_inst, hwnd, "STATIC", "Driver Folder:", 0, 0, 0, font_ui);
        let txt_folder = create_ctrl(h_inst, hwnd, "EDIT", "", ES_READONLY as u32 | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE, ID_TXT_FOLDER, font_ui);
        let btn_browse = create_ctrl(h_inst, hwnd, "BUTTON", "Browse...", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_BROWSE, font_ui);
        let lbl_driver = create_ctrl(h_inst, hwnd, "STATIC", "Driver Option:", 0, 0, 0, font_ui);
        let cmb_driver = create_ctrl(h_inst, hwnd, "COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32, 0, ID_CMB_DRIVER, font_ui);
        let lbl_drv_status = create_ctrl(h_inst, hwnd, "STATIC", "Select a driver folder to load .inf driver options.", 0, 0, ID_LBL_DRV_STATUS, font_ui);
        let btn_add = create_ctrl(h_inst, hwnd, "BUTTON", "Add Printer", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, ID_BTN_ADD, font_ui);
        let grp_config = create_ctrl(h_inst, hwnd, "BUTTON", "1. Printer & Driver Configuration", BS_GROUPBOX as u32, 0, ID_GRP_CONFIG, font_ui);

        let lst_queue = create_ctrl(
            h_inst, hwnd, "LISTBOX", "",
            WS_TABSTOP | WS_VSCROLL | WS_HSCROLL | LBS_EXTENDEDSEL as u32 | LBS_NOINTEGRALHEIGHT as u32,
            WS_EX_CLIENTEDGE, ID_LST_QUEUE, font_ui,
        );
        let btn_remove = create_ctrl(h_inst, hwnd, "BUTTON", "Remove Selected", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_REMOVE, font_ui);
        let btn_clear = create_ctrl(h_inst, hwnd, "BUTTON", "Clear All", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_CLEAR, font_ui);
        let btn_install_sel = create_ctrl(h_inst, hwnd, "BUTTON", "Install Selected", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_INSTALL_SEL, font_ui);
        let btn_install_all = create_ctrl(h_inst, hwnd, "BUTTON", "Install All", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_INSTALL_ALL, font_ui);
        let btn_export = create_ctrl(h_inst, hwnd, "BUTTON", "Export (.cmd / .ps1)", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_EXPORT, font_ui);
        let btn_export_exe = create_ctrl(h_inst, hwnd, "BUTTON", "Export (.exe)", WS_TABSTOP | BS_PUSHBUTTON as u32, 0, ID_BTN_EXPORT_EXE, font_ui);
        let grp_queue = create_ctrl(h_inst, hwnd, "BUTTON", "2. Printer Queue (Ctrl/Shift + Click for multi-select)", BS_GROUPBOX as u32, 0, ID_GRP_QUEUE, font_ui);

        let txt_log = create_ctrl(
            h_inst, hwnd, "EDIT", "",
            WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32,
            WS_EX_CLIENTEDGE, ID_TXT_LOG, font_mono,
        );
        let grp_log = create_ctrl(h_inst, hwnd, "BUTTON", "3. Execution Log", BS_GROUPBOX as u32, 0, ID_GRP_LOG, font_ui);

        let _ = AppendMenuW;

        let state = Box::new(AppState {
            hwnd,
            dpi,
            font_ui,
            font_mono,
            grp_config,
            lbl_ip,
            txt_ip,
            lbl_name,
            txt_name,
            lbl_folder,
            txt_folder,
            btn_browse,
            lbl_driver,
            cmb_driver,
            lbl_drv_status,
            btn_add,
            grp_queue,
            lst_queue,
            btn_remove,
            btn_clear,
            btn_install_sel,
            btn_install_all,
            btn_export,
            btn_export_exe,
            grp_log,
            txt_log,
            loaded_drivers: Vec::new(),
            queue: Vec::new(),
            config_path: get_config_path(),
            is_loading: false,
            is_installing: false,
        });

        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        state.layout(rc.right - rc.left, rc.bottom - rc.top);

        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        (*ptr).restore_config();
        return 0;
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;

    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = state.s(680);
            mmi.ptMinTrackSize.y = state.s(500);
            0
        }
        WM_SIZE => {
            let w = (lparam & 0xFFFF) as i32;
            let h = ((lparam >> 16) & 0xFFFF) as i32;
            state.layout(w, h);
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_CTLCOLORSTATIC => {
            let hdc = wparam as _;
            let ctrl = lparam as HWND;
            if ctrl == state.txt_log || ctrl == state.txt_folder {
                SetBkMode(hdc, OPAQUE as i32);
                SetBkColor(hdc, GetSysColor(COLOR_WINDOW));
                GetSysColorBrush(COLOR_WINDOW) as LRESULT
            } else {
                SetBkMode(hdc, OPAQUE as i32);
                SetBkColor(hdc, GetSysColor(COLOR_BTNFACE));
                GetSysColorBrush(COLOR_BTNFACE) as LRESULT
            }
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as i32;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            match (id, code) {
                (ID_TXT_IP, EN_CHANGE) | (ID_TXT_NAME, EN_CHANGE) => state.save_realtime(),
                (ID_CMB_DRIVER, CBN_SELCHANGE) => state.save_realtime(),
                (ID_BTN_BROWSE, _) => {
                    if let Some(folder) =
                        state.pick_folder_modal("Select folder containing printer driver (.inf)")
                    {
                        state.load_drivers_from(folder, None);
                    }
                }
                (ID_BTN_ADD, _) => state.on_add_printer(),
                (ID_BTN_REMOVE, _) => state.on_remove_selected(),
                (ID_BTN_CLEAR, _) => state.on_clear_all(),
                (ID_BTN_INSTALL_SEL, _) => state.on_install_selected(),
                (ID_BTN_INSTALL_ALL, _) => {
                    let all = state.queue.clone();
                    state.start_install(all);
                }
                (ID_BTN_EXPORT, _) => state.on_export(),
                (ID_BTN_EXPORT_EXE, _) => state.on_export_exe(),
                _ => {}
            }
            0
        }
        WM_APP_LOG => {
            let boxed = Box::from_raw(lparam as *mut String);
            state.append_log(&boxed);
            0
        }
        WM_APP_DONE => {
            let ok = wparam;
            let fail = lparam as usize;
            state.is_installing = false;
            state.set_buttons_enabled(true);
            let summary = format!("Batch finished: {ok} succeeded, {fail} failed.");
            state.append_log(&summary);
            show_msg(
                hwnd,
                &format!("Installation finished.\nSucceeded: {ok}\nFailed: {fail}"),
                "Printer Installer",
                MB_OK | MB_ICONINFORMATION,
            );
            0
        }
        WM_APP_EXPORT_DONE => {
            let boxed = Box::from_raw(lparam as *mut Result<(usize, String, u64), String>);
            state.is_installing = false;
            state.set_buttons_enabled(true);
            match *boxed {
                Ok((count, path, size_bytes)) => {
                    let size_mb = size_bytes as f64 / (1024.0 * 1024.0);
                    state.append_log(&format!(
                        "Built standalone executable '{path}' ({size_mb:.2} MB) with {count} printer(s)."
                    ));
                    show_msg(
                        hwnd,
                        &format!(
                            "Standalone executable created!\n\nFile: {path}\nSize: {size_mb:.2} MB\nPrinters bundled: {count}\n\nCopy and run this .exe on target machines."
                        ),
                        "Export EXE Successful",
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
                Err(e) => {
                    state.append_log(&format!("ERROR building standalone .exe: {e}"));
                    show_msg(
                        hwnd,
                        &format!("Failed to build standalone .exe: {e}"),
                        "Export EXE Error",
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            0
        }
        WM_CLOSE => {
            if state.is_installing {
                show_msg(
                    hwnd,
                    "An operation is currently in progress. Please wait until it finishes.",
                    "Printer Installer",
                    MB_OK | MB_ICONWARNING,
                );
                0
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            state.save_realtime();
            if !state.font_ui.is_null() {
                DeleteObject(state.font_ui as _);
            }
            if !state.font_mono.is_null() {
                DeleteObject(state.font_mono as _);
            }
            let _ = Box::from_raw(ptr);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_embedded_installer(dry_run: bool, silent: bool) -> i32 {
    if !silent {
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                AllocConsole();
            }
        }
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let extract_dir = std::env::temp_dir().join(format!(
        "pi_bundle_{}_{}",
        std::process::id(),
        nanos
    ));

    let exit_code = match extract_embedded_bundle(&extract_dir) {
        Ok(Some(items)) => {
            println!("Printer Installer - Standalone Bundle ({} printer(s))", items.len());
            let mut ok = 0usize;
            let mut fail = 0usize;
            for item in &items {
                let mut log = |m: &str| println!("{m}");
                match install_single_printer(item, &mut log, dry_run) {
                    Ok(()) => ok += 1,
                    Err(e) => {
                        eprintln!("ERROR ({}): {e}", item.display_name);
                        fail += 1;
                    }
                }
            }
            println!("\nCompleted: {ok} succeeded, {fail} failed.");
            if fail == 0 { 0 } else { 1 }
        }
        Ok(None) => {
            eprintln!("No embedded printer bundle found.");
            1
        }
        Err(e) => {
            eprintln!("Failed to extract embedded bundle: {e}");
            1
        }
    };

    let _ = fs::remove_dir_all(&extract_dir);

    if !silent {
        print!("\nPress Enter to exit...");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
    }

    exit_code
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let no_elevate = args.iter().any(|a| a == "--no-elevate");
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let silent = args.iter().any(|a| a == "--silent");

    if !no_elevate && !is_administrator() {
        match relaunch_as_admin() {
            Ok(()) => return,
            Err(e) => {
                show_msg(
                    null_mut(),
                    &format!("Administrator privileges are required to run Network Printer Installer.\n{e}"),
                    "Administrator Required",
                    MB_OK | MB_ICONERROR,
                );
                return;
            }
        }
    }

    if has_embedded_bundle() {
        let code = run_embedded_installer(dry_run, silent);
        std::process::exit(code);
    }

    unsafe {
        SetProcessDPIAware();
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        let h_inst = GetModuleHandleW(null());
        let class_name = to_wide("PrinterInstallerWin32");
        let admin_badge = if is_administrator() {
            "[Administrator]"
        } else {
            "[Standard User]"
        };
        let title = to_wide(&format!("Network Printer Installer {admin_badge}"));

        let h_icon_big = LoadImageW(h_inst, 1usize as *const u16, IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR);
        let h_icon_small = LoadImageW(h_inst, 1usize as *const u16, IMAGE_ICON, 16, 16, LR_DEFAULTCOLOR);

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: h_inst,
            hIcon: h_icon_big,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: h_icon_small,
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            780,
            640,
            null_mut(),
            null_mut(),
            h_inst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        if !h_icon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, h_icon_big as LPARAM);
        }
        if !h_icon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, h_icon_small as LPARAM);
        }
        ShowWindow(hwnd, SW_SHOW);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = DestroyWindow;
    }
}
