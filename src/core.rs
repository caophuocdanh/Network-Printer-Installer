use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::net::Ipv4Addr;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverOption {
    pub display_text: String,
    pub driver_name: String,
    pub driver_version: String,
    pub inf_path: PathBuf,
    pub inf_file_name: String,
    pub folder_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterItem {
    pub ip: String,
    pub display_name: String,
    pub driver_name: String,
    pub driver_version: String,
    pub inf_path: PathBuf,
    pub inf_file_name: String,
    pub folder_path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub ip_input: String,
    pub name_input: String,
    pub folder_input: String,
    pub selected_driver_name: String,
    pub queue: Vec<PrinterItem>,
}

pub fn get_config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("printer-installer.config.json");
            if candidate.exists() || fs::OpenOptions::new().write(true).create(true).truncate(false).open(&candidate).is_ok() {
                return candidate;
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let dir = PathBuf::from(appdata).join("PrinterInstaller");
        let _ = fs::create_dir_all(&dir);
        return dir.join("printer-installer.config.json");
    }
    PathBuf::from("printer-installer.config.json")
}

pub fn load_config_from(path: &Path) -> AppConfig {
    let Ok(text) = fs::read_to_string(path) else {
        return AppConfig::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_config_to(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
        }
    }
    let json = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Failed to serialize config: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json).map_err(|e| format!("Failed to write temp config: {e}"))?;
    if fs::rename(&tmp, path).is_err() {
        fs::write(path, &json).map_err(|e| format!("Failed to write config: {e}"))?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExportResult {
    pub output_dir: PathBuf,
    pub ps1_path: PathBuf,
    pub cmd_path: PathBuf,
    pub drivers_dir: PathBuf,
    pub printer_count: usize,
}

#[derive(Serialize, Deserialize)]
struct ExportedEntry {
    #[serde(rename = "IP")]
    ip: String,
    #[serde(rename = "DisplayName")]
    display_name: String,
    #[serde(rename = "DriverName")]
    driver_name: String,
    #[serde(rename = "InfRelativePath")]
    inf_relative_path: String,
}

#[cfg(windows)]
mod win32_uac {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    pub fn is_admin() -> bool {
        unsafe { IsUserAnAdmin() != 0 }
    }

    pub fn relaunch_as_admin() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let verb: Vec<u16> = OsStr::new("runas\0").encode_wide().collect();
        let file: Vec<u16> = exe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let res = unsafe {
            ShellExecuteW(
                core::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                core::ptr::null(),
                core::ptr::null(),
                1,
            )
        };
        if res <= 32 {
            Err(format!("Failed to elevate process (ShellExecuteW code {res})"))
        } else {
            Ok(())
        }
    }
}

pub fn is_administrator() -> bool {
    #[cfg(windows)]
    {
        win32_uac::is_admin()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn relaunch_as_admin() -> Result<(), String> {
    #[cfg(windows)]
    {
        win32_uac::relaunch_as_admin()
    }
    #[cfg(not(windows))]
    {
        Err("UAC elevation is only supported on Windows.".to_string())
    }
}

pub fn is_valid_ipv4(ip: &str) -> bool {
    ip.trim().parse::<Ipv4Addr>().is_ok()
}

/// Reads a text file handling UTF-16LE, UTF-16BE, UTF-8 BOM, and UTF-8/ANSI fallback.
fn read_text_auto(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Ok(String::from_utf16_lossy(&u16s));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return Ok(String::from_utf16_lossy(&u16s));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(&bytes[3..]).into_owned());
    }
    match String::from_utf8(bytes) {
        Ok(s) => Ok(s),
        Err(e) => Ok(String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

fn strip_inf_comment(line: &str) -> String {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => return line[..idx].trim().to_string(),
            _ => {}
        }
    }
    line.trim().to_string()
}

fn unquote_inf_value(val: &str) -> String {
    let mut v = val.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v = &v[1..v.len() - 1];
    }
    v.replace("\"\"", "\"")
}

fn resolve_inf_strings(text: &str, strings_map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if ch == '%' {
            let mut key = String::new();
            let mut closed = false;
            while let Some((_, c2)) = chars.next() {
                if c2 == '%' {
                    closed = true;
                    break;
                }
                key.push(c2);
            }
            if closed {
                if let Some(val) = strings_map.get(&key.to_ascii_lowercase()) {
                    out.push_str(val);
                } else {
                    out.push('%');
                    out.push_str(&key);
                    out.push('%');
                }
            } else {
                out.push('%');
                out.push_str(&key);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_inf_sections(content: &str) -> HashMap<String, Vec<String>> {
    let mut sections: HashMap<String, Vec<String>> = HashMap::new();
    let mut current = String::new();
    for raw_line in content.lines() {
        let line = strip_inf_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
            current = line[1..line.len() - 1].trim().to_ascii_lowercase();
            sections.entry(current.clone()).or_default();
            continue;
        }
        if !current.is_empty() {
            sections.entry(current.clone()).or_default().push(line);
        }
    }
    sections
}

fn collect_inf_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("Failed to read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            collect_inf_files(&path, out)?;
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("inf"))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Scans `folder` recursively for `.inf` files and extracts selectable driver/model options.
pub fn get_inf_driver_options(folder: &Path) -> Result<Vec<DriverOption>, String> {
    if !folder.is_dir() {
        return Err(format!("Driver folder does not exist: {}", folder.display()));
    }
    let resolved_folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let mut inf_files = Vec::new();
    collect_inf_files(&resolved_folder, &mut inf_files)?;
    inf_files.sort();

    let mut results = Vec::new();

    for inf_path in inf_files {
        let Ok(content) = read_text_auto(&inf_path) else {
            continue;
        };
        let sections = parse_inf_sections(&content);

        let mut strings_map: HashMap<String, String> = HashMap::new();
        if let Some(lines) = sections.get("strings") {
            for entry in lines {
                if let Some(eq) = entry.find('=') {
                    let k = entry[..eq].trim().to_ascii_lowercase();
                    let v = unquote_inf_value(&entry[eq + 1..]);
                    if !k.is_empty() {
                        strings_map.insert(k, v);
                    }
                }
            }
        }

        let mut driver_ver = String::new();
        if let Some(lines) = sections.get("version") {
            for entry in lines {
                if let Some(eq) = entry.find('=') {
                    if entry[..eq].trim().eq_ignore_ascii_case("DriverVer") {
                        driver_ver = resolve_inf_strings(entry[eq + 1..].trim(), &strings_map);
                        break;
                    }
                }
            }
        }

        let mut model_sections_to_read: Vec<String> = Vec::new();
        if let Some(lines) = sections.get("manufacturer") {
            for entry in lines {
                if let Some(eq) = entry.find('=') {
                    let rhs = entry[eq + 1..].trim();
                    let parts: Vec<&str> = rhs
                        .split(',')
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if let Some(first) = parts.first() {
                        let base = resolve_inf_strings(first, &strings_map);
                        if parts.len() == 1 {
                            model_sections_to_read.push(base);
                        } else {
                            for arch in &parts[1..] {
                                model_sections_to_read.push(format!("{base}.{arch}"));
                            }
                            model_sections_to_read.push(base);
                        }
                    }
                }
            }
        }

        let inf_file_name = inf_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("driver.inf")
            .to_string();
        let ver_suffix = if driver_ver.trim().is_empty() {
            String::new()
        } else {
            format!(" | Ver: {driver_ver}")
        };

        let mut seen = HashSet::new();
        let mut found_in_inf = false;

        for sec_name in model_sections_to_read {
            if let Some(sec_lines) = sections.get(&sec_name.to_ascii_lowercase()) {
                for entry in sec_lines {
                    if let Some(eq) = entry.find('=') {
                        let raw_model = unquote_inf_value(&entry[..eq]);
                        let model_name = resolve_inf_strings(&raw_model, &strings_map).trim().to_string();
                        if model_name.is_empty() {
                            continue;
                        }
                        if seen.insert(model_name.to_ascii_lowercase()) {
                            found_in_inf = true;
                            results.push(DriverOption {
                                display_text: format!("{model_name} [{inf_file_name}{ver_suffix}]"),
                                driver_name: model_name,
                                driver_version: driver_ver.clone(),
                                inf_path: inf_path.clone(),
                                inf_file_name: inf_file_name.clone(),
                                folder_path: resolved_folder.clone(),
                            });
                        }
                    }
                }
            }
        }

        if !found_in_inf {
            let fallback = inf_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("PrinterDriver")
                .to_string();
            results.push(DriverOption {
                display_text: format!("{fallback} (INF fallback) [{inf_file_name}{ver_suffix}]"),
                driver_name: fallback,
                driver_version: driver_ver,
                inf_path,
                inf_file_name,
                folder_path: resolved_folder.clone(),
            });
        }
    }

    Ok(results)
}

/// Installs a single network printer via `pnputil.exe` and Windows PrintManagement cmdlets.
pub fn install_single_printer(
    item: &PrinterItem,
    log: &mut dyn FnMut(&str),
    dry_run: bool,
) -> Result<(), String> {
    let ip = item.ip.trim();
    let printer_name = item.display_name.trim();
    let driver_name = item.driver_name.trim();
    let port_name = format!("IP_{ip}");

    if !is_valid_ipv4(ip) {
        return Err(format!("Invalid IPv4 address: {ip}"));
    }
    if printer_name.is_empty() {
        return Err("Printer display name cannot be empty.".to_string());
    }
    if driver_name.is_empty() {
        return Err("Driver name cannot be empty.".to_string());
    }
    if !item.inf_path.is_file() {
        return Err(format!("INF file not found: {}", item.inf_path.display()));
    }

    log(&format!("=== Installing '{printer_name}' ({ip}) ==="));
    log(&format!("Driver: {driver_name}"));
    log(&format!("INF: {}", item.inf_path.display()));

    if dry_run {
        log(&format!("[DryRun] pnputil.exe /add-driver \"{}\" /install", item.inf_path.display()));
        log(&format!("[DryRun] Add-PrinterDriver -Name \"{driver_name}\""));
        log(&format!("[DryRun] Add-PrinterPort -Name \"{port_name}\" -PrinterHostAddress \"{ip}\""));
        log(&format!("[DryRun] Add-Printer -Name \"{printer_name}\" -DriverName \"{driver_name}\" -PortName \"{port_name}\""));
        return Ok(());
    }

    if !is_administrator() {
        return Err("Administrator privileges are required to install printer drivers and ports.".to_string());
    }

    log("Step 1/4: Staging driver in Windows Driver Store (pnputil)...");
    let pnp = Command::new("pnputil.exe")
        .arg("/add-driver")
        .arg(&item.inf_path)
        .arg("/install")
        .output()
        .map_err(|e| format!("Failed to run pnputil.exe: {e}"))?;
    let code = pnp.status.code().unwrap_or(-1);
    if code != 0 && code != 3010 && code != 259 {
        let stderr = String::from_utf8_lossy(&pnp.stderr);
        let stdout = String::from_utf8_lossy(&pnp.stdout);
        return Err(format!("pnputil failed (exit {code}): {stdout} {stderr}"));
    }
    log(&format!("Driver store updated (exit code {code})."));

    log("Step 2/4 - 4/4: Registering driver, TCP/IP port, and printer...");
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$driver = $env:PI_DRIVER
$port = $env:PI_PORT
$ip = $env:PI_IP
$name = $env:PI_NAME

if (-not (Get-PrinterDriver -Name $driver -ErrorAction SilentlyContinue)) {
    Add-PrinterDriver -Name $driver -ErrorAction Stop
}
if (-not (Get-PrinterPort -Name $port -ErrorAction SilentlyContinue)) {
    Add-PrinterPort -Name $port -PrinterHostAddress $ip -ErrorAction Stop
}
if (-not (Get-Printer -Name $name -ErrorAction SilentlyContinue)) {
    Add-Printer -Name $name -DriverName $driver -PortName $port -ErrorAction Stop
} else {
    Set-Printer -Name $name -DriverName $driver -PortName $port -ErrorAction Stop
}
"#;

    let ps = Command::new("powershell.exe")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", ps_script])
        .env("PI_DRIVER", driver_name)
        .env("PI_PORT", &port_name)
        .env("PI_IP", ip)
        .env("PI_NAME", printer_name)
        .output()
        .map_err(|e| format!("Failed to run powershell.exe: {e}"))?;

    if !ps.status.success() {
        let stderr = String::from_utf8_lossy(&ps.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&ps.stdout).trim().to_string();
        let detail = match (stderr.is_empty(), stdout.is_empty()) {
            (false, false) => format!("{stderr} ({stdout})"),
            (false, true) => stderr,
            (true, false) => stdout,
            (true, true) => format!("exit code {}", ps.status.code().unwrap_or(-1)),
        };
        return Err(format!("PrintManagement failed: {detail}"));
    }

    log(&format!("Successfully configured printer '{printer_name}'."));
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("Failed to create {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("Failed to read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target)?;
        } else {
            fs::copy(&path, &target)
                .map_err(|e| format!("Failed to copy {} to {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

fn prepare_driver_bundle(
    printers: &[PrinterItem],
    resolved_target: &Path,
) -> Result<(Vec<(PathBuf, String)>, Vec<ExportedEntry>), String> {
    if printers.is_empty() {
        return Err("Printer list is empty. Add at least one printer before exporting.".to_string());
    }

    let mut folder_map: HashMap<PathBuf, String> = HashMap::new();
    let mut unique_folders: Vec<(PathBuf, String)> = Vec::new();
    let mut counter: usize = 0;
    let mut exported_entries: Vec<ExportedEntry> = Vec::with_capacity(printers.len());

    for p in printers {
        let inf_dir = p.inf_path.parent().unwrap_or(&p.folder_path);
        let src_folder = fs::canonicalize(inf_dir).unwrap_or_else(|_| inf_dir.to_path_buf());
        let src_inf = fs::canonicalize(&p.inf_path).unwrap_or_else(|_| p.inf_path.clone());

        if resolved_target.starts_with(&src_folder) {
            return Err(format!(
                "Output path '{}' cannot be inside source driver folder '{}'.",
                resolved_target.display(),
                src_folder.display()
            ));
        }

        let sub_name = if let Some(existing) = folder_map.get(&src_folder) {
            existing.clone()
        } else {
            counter += 1;
            let leaf = src_folder
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("driver");
            let safe_leaf: String = leaf
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let sub = format!("{counter:02}_{safe_leaf}");
            folder_map.insert(src_folder.clone(), sub.clone());
            unique_folders.push((src_folder.clone(), sub.clone()));
            sub
        };

        let rel_inside = src_inf
            .strip_prefix(&src_folder)
            .map_err(|_| format!("INF {} is outside driver folder {}", src_inf.display(), src_folder.display()))?;
        let rel_from_root = Path::new("drivers").join(&sub_name).join(rel_inside);
        let rel_str = rel_from_root.to_string_lossy().replace('/', "\\");

        exported_entries.push(ExportedEntry {
            ip: p.ip.clone(),
            display_name: p.display_name.clone(),
            driver_name: p.driver_name.clone(),
            inf_relative_path: rel_str,
        });
    }

    Ok((unique_folders, exported_entries))
}

/// Exports a portable installation bundle (`install-printers.ps1`, `install-printers.cmd`, `drivers/`).
pub fn export_printer_package(
    printers: &[PrinterItem],
    output_dir: &Path,
) -> Result<ExportResult, String> {
    if printers.is_empty() {
        return Err("Printer list is empty. Add at least one printer before exporting.".to_string());
    }

    fs::create_dir_all(output_dir)
        .map_err(|e| format!("Failed to create {}: {e}", output_dir.display()))?;
    let resolved_out = fs::canonicalize(output_dir).unwrap_or_else(|_| output_dir.to_path_buf());
    let (unique_folders, exported_entries) = prepare_driver_bundle(printers, &resolved_out)?;

    let drivers_root = resolved_out.join("drivers");
    fs::create_dir_all(&drivers_root)
        .map_err(|e| format!("Failed to create {}: {e}", drivers_root.display()))?;

    for (src_folder, sub_name) in &unique_folders {
        let dest_driver_dir = drivers_root.join(sub_name);
        copy_dir_recursive(src_folder, &dest_driver_dir)?;
    }

    let json_payload = serde_json::to_string_pretty(&exported_entries)
        .map_err(|e| format!("Failed to serialize export JSON: {e}"))?;

    let ps1_path = resolved_out.join("install-printers.ps1");
    let cmd_path = resolved_out.join("install-printers.cmd");

    let ps1_content = format!(
        r#"#Requires -Version 5.1
<#
.SYNOPSIS
    Portable auto-installer generated by Printer Installer.
#>

$ErrorActionPreference = 'Stop'

function Test-IsAdmin {{
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $pr = New-Object Security.Principal.WindowsPrincipal($id)
    return $pr.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}}

if (-not (Test-IsAdmin)) {{
    Write-Host 'Requesting Administrator privileges...' -ForegroundColor Yellow
    $argList = '-NoProfile -ExecutionPolicy Bypass -File "' + $PSCommandPath + '"'
    Start-Process -FilePath 'powershell.exe' -ArgumentList $argList -Verb RunAs -Wait
    exit $LASTEXITCODE
}}

$printersJson = @'
{json_payload}
'@

$printers = $printersJson | ConvertFrom-Json
if ($printers -isnot [System.Array]) {{
    $printers = @($printers)
}}

$successCount = 0
$failCount = 0

foreach ($item in $printers) {{
    $ip = $item.IP.Trim()
    $name = $item.DisplayName.Trim()
    $driver = $item.DriverName.Trim()
    $infFull = Join-Path $PSScriptRoot $item.InfRelativePath
    $portName = "IP_$ip"

    Write-Host "`n=== Installing '$name' ($ip) ===" -ForegroundColor Cyan
    try {{
        if (-not (Test-Path -LiteralPath $infFull -PathType Leaf)) {{
            throw "INF file not found: $infFull"
        }}

        Write-Host "1/4 Staging driver via pnputil..."
        $pnpOut = & pnputil.exe /add-driver "$infFull" /install 2>&1
        if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne 3010 -and $LASTEXITCODE -ne 259) {{
            throw "pnputil failed (exit $LASTEXITCODE): $($pnpOut -join ' ')"
        }}

        Write-Host "2/4 Registering driver '$driver'..."
        if (-not (Get-PrinterDriver -Name $driver -ErrorAction SilentlyContinue)) {{
            Add-PrinterDriver -Name $driver -ErrorAction Stop
        }}

        Write-Host "3/4 Ensuring TCP/IP port '$portName'..."
        if (-not (Get-PrinterPort -Name $portName -ErrorAction SilentlyContinue)) {{
            Add-PrinterPort -Name $portName -PrinterHostAddress $ip -ErrorAction Stop
        }}

        Write-Host "4/4 Configuring printer '$name'..."
        if (-not (Get-Printer -Name $name -ErrorAction SilentlyContinue)) {{
            Add-Printer -Name $name -DriverName $driver -PortName $portName -ErrorAction Stop
        }} else {{
            Set-Printer -Name $name -DriverName $driver -PortName $portName -ErrorAction Stop
        }}

        Write-Host "OK: '$name' installed." -ForegroundColor Green
        $successCount++
    }} catch {{
        Write-Host "ERROR ('$name'): $($_.Exception.Message)" -ForegroundColor Red
        $failCount++
    }}
}}

Write-Host "`nCompleted: $successCount succeeded, $failCount failed." -ForegroundColor Cyan
"#
    );

    let cmd_content = "@echo off\r\nsetlocal\r\npowershell.exe -NoProfile -ExecutionPolicy Bypass -File \"%~dp0install-printers.ps1\"\r\necho.\r\npause\r\n";

    fs::write(&ps1_path, ps1_content).map_err(|e| format!("Failed to write {}: {e}", ps1_path.display()))?;
    fs::write(&cmd_path, cmd_content).map_err(|e| format!("Failed to write {}: {e}", cmd_path.display()))?;

    Ok(ExportResult {
        output_dir: resolved_out,
        ps1_path,
        cmd_path,
        drivers_dir: drivers_root,
        printer_count: exported_entries.len(),
    })
}

const BUNDLE_MAGIC: &[u8; 8] = b"PIBUNDLE";

fn collect_bundle_files(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<(PathBuf, String)>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("Failed to read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if rel_prefix.is_empty() {
            name
        } else {
            format!("{rel_prefix}/{name}")
        };
        if path.is_dir() {
            collect_bundle_files(&path, &rel, out)?;
        } else {
            out.push((path, rel));
        }
    }
    Ok(())
}

fn sanitize_relative_path(rel: &str) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for part in rel.replace('\\', "/").split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err(format!("Unsafe relative path in bundle: {rel}"));
        }
        let p = Path::new(part);
        for comp in p.components() {
            match comp {
                Component::Normal(s) => clean.push(s),
                _ => return Err(format!("Invalid path component in bundle: {rel}")),
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("Empty relative path in bundle.".to_string());
    }
    Ok(clean)
}

/// Builds a standalone self-extracting, self-installing `.exe` using `stub_exe` as the base binary.
pub fn build_standalone_exe_from_stub(
    printers: &[PrinterItem],
    stub_exe: &Path,
    output_exe: &Path,
) -> Result<usize, String> {
    if printers.is_empty() {
        return Err("Printer list is empty. Add at least one printer before exporting.".to_string());
    }
    if let Some(parent) = output_exe.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }
    }
    let resolved_parent = output_exe
        .parent()
        .and_then(|p| {
            if p.as_os_str().is_empty() {
                None
            } else {
                fs::canonicalize(p).ok()
            }
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let resolved_target = resolved_parent.join(
        output_exe
            .file_name()
            .ok_or_else(|| "Invalid output executable path.".to_string())?,
    );

    let (unique_folders, exported_entries) = prepare_driver_bundle(printers, &resolved_target)?;
    let manifest_bytes = serde_json::to_vec(&exported_entries)
        .map_err(|e| format!("Failed to serialize bundle manifest: {e}"))?;

    let mut files_to_pack: Vec<(PathBuf, String)> = Vec::new();
    for (src_folder, sub_name) in &unique_folders {
        let prefix = format!("drivers/{sub_name}");
        collect_bundle_files(src_folder, &prefix, &mut files_to_pack)?;
    }
    files_to_pack.sort_by(|a, b| a.1.cmp(&b.1));

    // Copy stub executable first, stripping any existing embedded bundle if the stub itself had one.
    let stub_file = fs::File::open(stub_exe)
        .map_err(|e| format!("Failed to open stub executable {}: {e}", stub_exe.display()))?;
    let stub_total_len = stub_file
        .metadata()
        .map_err(|e| format!("Failed to stat stub executable: {e}"))?
        .len();
    let base_exe_len = match read_bundle_footer_from_file(&stub_file, stub_total_len)? {
        Some(payload_len) => stub_total_len - 16 - payload_len,
        None => stub_total_len,
    };

    let tmp_out = output_exe.with_extension("exe.tmp");
    {
        let out_file = fs::File::create(&tmp_out)
            .map_err(|e| format!("Failed to create {}: {e}", tmp_out.display()))?;
        let mut writer = BufWriter::new(out_file);
        let mut reader = BufReader::new(stub_file);
        std::io::copy(&mut reader.by_ref().take(base_exe_len), &mut writer)
            .map_err(|e| format!("Failed to copy stub executable: {e}"))?;

        let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
        let manifest_len = u32::try_from(manifest_bytes.len())
            .map_err(|_| "Manifest is too large.".to_string())?;
        encoder
            .write_all(&manifest_len.to_le_bytes())
            .map_err(|e| format!("Failed to write manifest header: {e}"))?;
        encoder
            .write_all(&manifest_bytes)
            .map_err(|e| format!("Failed to write manifest: {e}"))?;

        let file_count = u32::try_from(files_to_pack.len())
            .map_err(|_| "Too many driver files in bundle.".to_string())?;
        encoder
            .write_all(&file_count.to_le_bytes())
            .map_err(|e| format!("Failed to write file count: {e}"))?;

        for (src_path, rel_path) in &files_to_pack {
            let rel_bytes = rel_path.as_bytes();
            let rel_len = u32::try_from(rel_bytes.len())
                .map_err(|_| format!("Path too long: {rel_path}"))?;
            let mut src_file = fs::File::open(src_path)
                .map_err(|e| format!("Failed to open {}: {e}", src_path.display()))?;
            let file_len = src_file
                .metadata()
                .map_err(|e| format!("Failed to stat {}: {e}", src_path.display()))?
                .len();

            encoder
                .write_all(&rel_len.to_le_bytes())
                .map_err(|e| format!("Failed to write path length: {e}"))?;
            encoder
                .write_all(rel_bytes)
                .map_err(|e| format!("Failed to write path: {e}"))?;
            encoder
                .write_all(&file_len.to_le_bytes())
                .map_err(|e| format!("Failed to write file length: {e}"))?;
            std::io::copy(&mut src_file, &mut encoder)
                .map_err(|e| format!("Failed to compress {}: {e}", src_path.display()))?;
        }

        let compressed = encoder
            .finish()
            .map_err(|e| format!("Failed to finalize compression: {e}"))?;
        let payload_len = compressed.len() as u64;
        writer
            .write_all(&compressed)
            .map_err(|e| format!("Failed to write compressed payload: {e}"))?;
        writer
            .write_all(&payload_len.to_le_bytes())
            .map_err(|e| format!("Failed to write payload length: {e}"))?;
        writer
            .write_all(BUNDLE_MAGIC)
            .map_err(|e| format!("Failed to write bundle magic: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("Failed to flush {}: {e}", tmp_out.display()))?;
    }

    if output_exe.exists() {
        let _ = fs::remove_file(output_exe);
    }
    fs::rename(&tmp_out, output_exe).map_err(|e| {
        let _ = fs::remove_file(&tmp_out);
        format!("Failed to finalize {}: {e}", output_exe.display())
    })?;

    Ok(exported_entries.len())
}

/// Builds a suggested `.exe` filename from the queued printer display names.
pub fn suggest_exe_filename(printers: &[PrinterItem]) -> String {
    let Some(first) = printers.first() else {
        return "install-printers.exe".to_string();
    };
    let sanitized: String = first
        .display_name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let base = sanitized.trim_matches(|c: char| c == ' ' || c == '.');
    let stem = if base.is_empty() {
        "install-printers"
    } else {
        base
    };
    if printers.len() > 1 {
        format!("{stem}_+{}.exe", printers.len() - 1)
    } else {
        format!("{stem}.exe")
    }
}

/// Builds a standalone `.exe` using the currently running executable as the stub.
pub fn build_standalone_exe(printers: &[PrinterItem], output_exe: &Path) -> Result<usize, String> {
    let stub = std::env::current_exe()
        .map_err(|e| format!("Failed to locate current executable: {e}"))?;
    build_standalone_exe_from_stub(printers, &stub, output_exe)
}

fn read_bundle_footer_from_file(mut file: &fs::File, total_len: u64) -> Result<Option<u64>, String> {
    if total_len < 16 {
        return Ok(None);
    }
    file.seek(SeekFrom::End(-16))
        .map_err(|e| format!("Failed to seek executable footer: {e}"))?;
    let mut footer = [0u8; 16];
    file.read_exact(&mut footer)
        .map_err(|e| format!("Failed to read executable footer: {e}"))?;
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind executable: {e}"))?;

    if &footer[8..16] != BUNDLE_MAGIC {
        return Ok(None);
    }
    let payload_len = u64::from_le_bytes(footer[0..8].try_into().unwrap());
    if payload_len == 0 || payload_len > total_len - 16 {
        return Err("Corrupted embedded bundle footer length.".to_string());
    }
    Ok(Some(payload_len))
}

pub fn has_embedded_bundle_in(exe_path: &Path) -> bool {
    let Ok(file) = fs::File::open(exe_path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    matches!(read_bundle_footer_from_file(&file, meta.len()), Ok(Some(_)))
}

pub fn has_embedded_bundle() -> bool {
    std::env::current_exe()
        .map(|p| has_embedded_bundle_in(&p))
        .unwrap_or(false)
}

fn read_u32_le<R: Read>(r: &mut R) -> Result<u32, String> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)
        .map_err(|e| format!("Failed to read bundle u32: {e}"))?;
    Ok(u32::from_le_bytes(buf))
}

fn read_u64_le<R: Read>(r: &mut R) -> Result<u64, String> {
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf)
        .map_err(|e| format!("Failed to read bundle u64: {e}"))?;
    Ok(u64::from_le_bytes(buf))
}

pub fn extract_embedded_bundle_from_exe(
    exe_path: &Path,
    extract_dir: &Path,
) -> Result<Option<Vec<PrinterItem>>, String> {
    let mut file = fs::File::open(exe_path)
        .map_err(|e| format!("Failed to open {}: {e}", exe_path.display()))?;
    let total_len = file
        .metadata()
        .map_err(|e| format!("Failed to stat {}: {e}", exe_path.display()))?
        .len();
    let Some(payload_len) = read_bundle_footer_from_file(&file, total_len)? else {
        return Ok(None);
    };

    let payload_offset = total_len - 16 - payload_len;
    file.seek(SeekFrom::Start(payload_offset))
        .map_err(|e| format!("Failed to seek bundle payload: {e}"))?;

    let mut decoder = GzDecoder::new(BufReader::new(file.take(payload_len)));
    let manifest_len = read_u32_le(&mut decoder)? as usize;
    if manifest_len == 0 || manifest_len > 64 * 1024 * 1024 {
        return Err("Invalid embedded bundle manifest size.".to_string());
    }
    let mut manifest_buf = vec![0u8; manifest_len];
    decoder
        .read_exact(&mut manifest_buf)
        .map_err(|e| format!("Failed to read bundle manifest: {e}"))?;
    let entries: Vec<ExportedEntry> = serde_json::from_slice(&manifest_buf)
        .map_err(|e| format!("Failed to parse bundle manifest: {e}"))?;

    fs::create_dir_all(extract_dir)
        .map_err(|e| format!("Failed to create temp extract dir {}: {e}", extract_dir.display()))?;

    let file_count = read_u32_le(&mut decoder)?;
    for _ in 0..file_count {
        let rel_len = read_u32_le(&mut decoder)? as usize;
        if rel_len == 0 || rel_len > 32 * 1024 {
            return Err("Invalid file path length in bundle.".to_string());
        }
        let mut rel_buf = vec![0u8; rel_len];
        decoder
            .read_exact(&mut rel_buf)
            .map_err(|e| format!("Failed to read bundled file path: {e}"))?;
        let rel_str = String::from_utf8(rel_buf)
            .map_err(|_| "Invalid UTF-8 path in bundle.".to_string())?;
        let rel_clean = sanitize_relative_path(&rel_str)?;
        let file_len = read_u64_le(&mut decoder)?;

        let dst_path = extract_dir.join(&rel_clean);
        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }
        let out_file = fs::File::create(&dst_path)
            .map_err(|e| format!("Failed to create {}: {e}", dst_path.display()))?;
        let mut writer = BufWriter::new(out_file);
        let copied = std::io::copy(&mut decoder.by_ref().take(file_len), &mut writer)
            .map_err(|e| format!("Failed to extract {}: {e}", dst_path.display()))?;
        if copied != file_len {
            return Err(format!("Truncated file in bundle: {rel_str}"));
        }
        writer
            .flush()
            .map_err(|e| format!("Failed to flush {}: {e}", dst_path.display()))?;
    }

    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let rel_inf = sanitize_relative_path(&entry.inf_relative_path)?;
        let inf_path = extract_dir.join(&rel_inf);
        let inf_file_name = inf_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("driver.inf")
            .to_string();
        items.push(PrinterItem {
            ip: entry.ip,
            display_name: entry.display_name,
            driver_name: entry.driver_name,
            driver_version: String::new(),
            inf_path,
            inf_file_name,
            folder_path: extract_dir.join("drivers"),
        });
    }

    Ok(Some(items))
}

pub fn extract_embedded_bundle(extract_dir: &Path) -> Result<Option<Vec<PrinterItem>>, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("Failed to locate current executable: {e}"))?;
    extract_embedded_bundle_from_exe(&exe, extract_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("printer_installer_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_utf16le(path: &Path, text: &str) {
        let mut bytes = vec![0xFFu8, 0xFEu8];
        for u in text.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn test_ipv4_validation() {
        assert!(is_valid_ipv4("192.168.1.50"));
        assert!(is_valid_ipv4(" 10.0.0.1 "));
        assert!(!is_valid_ipv4("999.1.1.1"));
        assert!(!is_valid_ipv4("192.168.1"));
        assert!(!is_valid_ipv4(""));
        assert!(!is_valid_ipv4("::1"));
    }

    #[test]
    fn test_inf_parsing_and_export() {
        let root = make_temp_dir("inf_export");
        let drv1 = root.join("HP_Driver");
        let drv2 = root.join("Canon_Driver");
        fs::create_dir_all(&drv1).unwrap();
        fs::create_dir_all(&drv2).unwrap();

        let inf1 = drv1.join("hp_universal.inf");
        write_utf16le(
            &inf1,
            "[Version]\r\nSignature=\"$Windows NT$\"\r\nDriverVer=06/21/2024,10.0.1.5\r\n\r\n[Manufacturer]\r\n%Mfg%=HPModels,NTamd64\r\n\r\n[HPModels.NTamd64]\r\n%ModelA%=InstallA, USBPRINT\\HP_M404\r\n%ModelB%=InstallB, WSDPRINT\\HP_M428 ; comment\r\n\r\n[Strings]\r\nMfg=\"HP Inc.\"\r\nModelA=\"HP LaserJet Pro M404dn\"\r\nModelB=\"HP LaserJet Pro MFP M428fdw\"\r\n",
        );

        let inf2 = drv2.join("canon_generic.inf");
        fs::write(&inf2, "[Version]\nSignature=\"$Windows NT$\"\nDriverVer=01/15/2025,2.1.0.0\n").unwrap();

        let opts1 = get_inf_driver_options(&drv1).unwrap();
        assert_eq!(opts1.len(), 2);
        assert_eq!(opts1[0].driver_name, "HP LaserJet Pro M404dn");
        assert_eq!(opts1[1].driver_name, "HP LaserJet Pro MFP M428fdw");
        assert_eq!(opts1[0].driver_version, "06/21/2024,10.0.1.5");

        let opts2 = get_inf_driver_options(&drv2).unwrap();
        assert_eq!(opts2.len(), 1);
        assert_eq!(opts2[0].driver_name, "canon_generic");

        let p1 = PrinterItem {
            ip: "192.168.1.50".to_string(),
            display_name: "Office HP M404".to_string(),
            driver_name: opts1[0].driver_name.clone(),
            driver_version: opts1[0].driver_version.clone(),
            inf_path: opts1[0].inf_path.clone(),
            inf_file_name: opts1[0].inf_file_name.clone(),
            folder_path: opts1[0].folder_path.clone(),
        };
        let p2 = PrinterItem {
            ip: "192.168.1.51".to_string(),
            display_name: "Office HP M428".to_string(),
            driver_name: opts1[1].driver_name.clone(),
            driver_version: opts1[1].driver_version.clone(),
            inf_path: opts1[1].inf_path.clone(),
            inf_file_name: opts1[1].inf_file_name.clone(),
            folder_path: opts1[1].folder_path.clone(),
        };
        let p3 = PrinterItem {
            ip: "192.168.1.52".to_string(),
            display_name: "Lobby Canon".to_string(),
            driver_name: opts2[0].driver_name.clone(),
            driver_version: opts2[0].driver_version.clone(),
            inf_path: opts2[0].inf_path.clone(),
            inf_file_name: opts2[0].inf_file_name.clone(),
            folder_path: opts2[0].folder_path.clone(),
        };

        let mut logs = Vec::new();
        install_single_printer(&p1, &mut |m| logs.push(m.to_string()), true).unwrap();
        assert!(logs.iter().any(|l| l.contains("Add-PrinterPort -Name \"IP_192.168.1.50\"")));

        let out_dir = root.join("ExportedBundle");
        let exp = export_printer_package(&[p1, p2, p3], &out_dir).unwrap();
        assert_eq!(exp.printer_count, 3);
        assert!(exp.ps1_path.is_file());
        assert!(exp.cmd_path.is_file());

        let subdirs: Vec<_> = fs::read_dir(&exp.drivers_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .collect();
        assert_eq!(subdirs.len(), 2);

        let ps1_text = fs::read_to_string(&exp.ps1_path).unwrap();
        assert!(ps1_text.contains("drivers\\\\01_HP_Driver\\\\hp_universal.inf"));
        assert!(ps1_text.contains("drivers\\\\02_Canon_Driver\\\\canon_generic.inf"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_config_roundtrip() {
        let root = make_temp_dir("config");
        let cfg_path = root.join("printer-installer.config.json");

        let cfg = AppConfig {
            ip_input: "192.168.1.99".to_string(),
            name_input: "Máy in Phòng Kế Toán".to_string(),
            folder_input: "C:\\Drivers\\HP".to_string(),
            selected_driver_name: "HP LaserJet Pro".to_string(),
            queue: vec![PrinterItem {
                ip: "192.168.1.50".to_string(),
                display_name: "Printer 1".to_string(),
                driver_name: "HP LaserJet Pro".to_string(),
                driver_version: "1.0".to_string(),
                inf_path: PathBuf::from("C:\\Drivers\\HP\\hp.inf"),
                inf_file_name: "hp.inf".to_string(),
                folder_path: PathBuf::from("C:\\Drivers\\HP"),
            }],
        };

        save_config_to(&cfg_path, &cfg).unwrap();
        let loaded = load_config_from(&cfg_path);
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_export_rejects_output_inside_source() {
        let root = make_temp_dir("export_inside");
        let drv = root.join("HP_Driver");
        fs::create_dir_all(&drv).unwrap();
        let inf = drv.join("hp.inf");
        fs::write(&inf, "[Version]\nSignature=\"$Windows NT$\"\n").unwrap();

        let item = PrinterItem {
            ip: "192.168.1.50".to_string(),
            display_name: "HP Office".to_string(),
            driver_name: "HP Universal".to_string(),
            driver_version: "1.0".to_string(),
            inf_path: inf,
            inf_file_name: "hp.inf".to_string(),
            folder_path: drv.clone(),
        };

        let nested_out = drv.join("SubExport");
        let err = export_printer_package(&[item], &nested_out).unwrap_err();
        assert!(err.contains("cannot be inside source driver folder"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_standalone_exe_bundle_roundtrip() {
        let root = make_temp_dir("exe_bundle");
        let drv = root.join("Brother_Driver");
        let sub = drv.join("amd64");
        fs::create_dir_all(&sub).unwrap();

        let inf = drv.join("brother.inf");
        fs::write(&inf, "[Version]\nSignature=\"$Windows NT$\"\n").unwrap();
        let dll = sub.join("brother.dll");
        fs::write(&dll, b"DUMMY_DLL_DATA").unwrap();

        let stub = root.join("stub.exe");
        fs::write(&stub, b"MZ_FAKE_STUB_BINARY_CONTENT").unwrap();
        assert!(!has_embedded_bundle_in(&stub));

        let item = PrinterItem {
            ip: "192.168.1.60".to_string(),
            display_name: "Brother Reception".to_string(),
            driver_name: "Brother HL-L2375DW".to_string(),
            driver_version: "2.0".to_string(),
            inf_path: inf,
            inf_file_name: "brother.inf".to_string(),
            folder_path: drv,
        };

        let out_exe = root.join("install-printers.exe");
        let count = build_standalone_exe_from_stub(&[item], &stub, &out_exe).unwrap();
        assert_eq!(count, 1);
        assert!(has_embedded_bundle_in(&out_exe));

        let extract_dir = root.join("extracted");
        let extracted = extract_embedded_bundle_from_exe(&out_exe, &extract_dir)
            .unwrap()
            .expect("bundle should be present");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].ip, "192.168.1.60");
        assert_eq!(extracted[0].display_name, "Brother Reception");
        assert_eq!(extracted[0].driver_name, "Brother HL-L2375DW");
        assert!(extracted[0].inf_path.is_file());
        assert_eq!(
            fs::read(extract_dir.join("drivers/01_Brother_Driver/amd64/brother.dll")).unwrap(),
            b"DUMMY_DLL_DATA"
        );

        let mut logs = Vec::new();
        install_single_printer(&extracted[0], &mut |m| logs.push(m.to_string()), true).unwrap();
        assert!(logs.iter().any(|l| l.contains("Add-PrinterPort -Name \"IP_192.168.1.60\"")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_bundle_only_packs_inf_parent_folder() {
        let root = make_temp_dir("inf_parent_only");
        let drivers_root = root.join("AllDrivers");
        let selected_drv = drivers_root.join("Canon_2900");
        let unrelated_drv = drivers_root.join("Unrelated_Huge_Brand");
        fs::create_dir_all(&selected_drv).unwrap();
        fs::create_dir_all(&unrelated_drv).unwrap();

        let inf = selected_drv.join("canon.inf");
        fs::write(&inf, "[Version]\nSignature=\"$Windows NT$\"\n").unwrap();
        let unrelated_file = unrelated_drv.join("huge_setup.bin");
        fs::write(&unrelated_file, vec![0xAAu8; 4096]).unwrap();

        let stub = root.join("stub.exe");
        fs::write(&stub, b"MZ_STUB").unwrap();

        // Simulate user browsing top-level AllDrivers folder while picking Canon_2900/canon.inf
        let item = PrinterItem {
            ip: "192.168.1.70".to_string(),
            display_name: "Canon Office".to_string(),
            driver_name: "Canon LBP2900".to_string(),
            driver_version: "1.0".to_string(),
            inf_path: inf,
            inf_file_name: "canon.inf".to_string(),
            folder_path: drivers_root,
        };

        let out_exe = root.join("Canon Office.exe");
        build_standalone_exe_from_stub(&[item], &stub, &out_exe).unwrap();

        let extract_dir = root.join("extracted");
        let extracted = extract_embedded_bundle_from_exe(&out_exe, &extract_dir)
            .unwrap()
            .unwrap();
        assert!(extracted[0].inf_path.is_file());
        assert!(!extract_dir.join("drivers/01_AllDrivers").exists());
        assert!(extract_dir.join("drivers/01_Canon_2900/canon.inf").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_suggest_exe_filename() {
        assert_eq!(suggest_exe_filename(&[]), "install-printers.exe");

        let mk = |name: &str| PrinterItem {
            ip: "192.168.1.10".to_string(),
            display_name: name.to_string(),
            driver_name: "Drv".to_string(),
            driver_version: "1.0".to_string(),
            inf_path: PathBuf::from("drv.inf"),
            inf_file_name: "drv.inf".to_string(),
            folder_path: PathBuf::from("."),
        };

        assert_eq!(
            suggest_exe_filename(&[mk("HP LaserJet: Room 2/A")]),
            "HP LaserJet_ Room 2_A.exe"
        );
        assert_eq!(
            suggest_exe_filename(&[mk("Canon Office"), mk("Brother Lobby"), mk("HP HR")]),
            "Canon Office_+2.exe"
        );
        assert_eq!(suggest_exe_filename(&[mk("...")]), "install-printers.exe");
    }
}
