use std::{
    collections::HashMap,
    iter::FromIterator,
    net::IpAddr,
    sync::{Arc, Mutex},
};

use cidr_utils::cidr::IpCidr;
use sciter::Value;

use hbb_common::{
    allow_err,
    config::{LocalConfig, PeerConfig},
    log,
};

#[cfg(not(feature = "flutter"))]
use crate::ui_session_interface::Session;
use crate::{common::get_app_name, ipc, ui_interface::*};

mod cm;
#[cfg(feature = "inline")]
pub mod inline;
pub mod remote;

#[allow(dead_code)]
type Status = (i32, bool, i64, String);

lazy_static::lazy_static! {
    // stupid workaround for https://sciter.com/forums/topic/crash-on-latest-tis-mac-sdk-sometimes/
    static ref STUPID_VALUES: Mutex<Vec<Arc<Vec<Value>>>> = Default::default();
}

#[cfg(not(feature = "flutter"))]
lazy_static::lazy_static! {
    pub static ref CUR_SESSION: Arc<Mutex<Option<Session<remote::SciterHandler>>>> = Default::default();
}

struct UIHostHandler;

pub fn start(args: &mut [String]) {
    #[cfg(target_os = "macos")]
    crate::platform::delegate::show_dock();
    #[cfg(all(target_os = "linux", feature = "inline"))]
    {
        let app_dir = std::env::var("APPDIR").unwrap_or("".to_string());
        let mut so_path = "/usr/share/zzdesk/libsciter-gtk.so".to_owned();
        for (prefix, dir) in [
            ("", "/usr"),
            ("", "/app"),
            (&app_dir, "/usr"),
            (&app_dir, "/app"),
        ]
        .iter()
        {
            let path = format!("{prefix}{dir}/share/zzdesk/libsciter-gtk.so");
            if std::path::Path::new(&path).exists() {
                so_path = path;
                break;
            }
        }
        sciter::set_library(&so_path).ok();
    }
    #[cfg(windows)]
    // Check if there is a sciter.dll nearby.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let sciter_dll_path = parent.join("sciter.dll");
            if sciter_dll_path.exists() {
                // Try to set the sciter dll.
                let p = sciter_dll_path.to_string_lossy().to_string();
                log::debug!("Found dll:{}, \n {:?}", p, sciter::set_library(&p));
            }
        }
    }
    // https://github.com/c-smile/sciter-sdk/blob/master/include/sciter-x-types.h
    // https://github.com/zzdesk/zzdesk/issues/132#issuecomment-886069737
    #[cfg(windows)]
    allow_err!(sciter::set_options(sciter::RuntimeOptions::GfxLayer(
        sciter::GFX_LAYER::WARP
    )));
    use sciter::SCRIPT_RUNTIME_FEATURES::*;
    allow_err!(sciter::set_options(sciter::RuntimeOptions::ScriptFeatures(
        ALLOW_FILE_IO as u8 | ALLOW_SOCKET_IO as u8 | ALLOW_EVAL as u8 | ALLOW_SYSINFO as u8
    )));
    let mut frame = sciter::WindowBuilder::main_window().create();
    #[cfg(windows)]
    allow_err!(sciter::set_options(sciter::RuntimeOptions::UxTheming(true)));
    frame.set_title(&crate::get_app_name());
    #[cfg(target_os = "macos")]
    crate::platform::delegate::make_menubar(frame.get_host(), args.is_empty());
    #[cfg(windows)]
    crate::platform::try_set_window_foreground(frame.get_hwnd() as _);
    let page;
    if args.len() > 1 && args[0] == "--play" {
        args[0] = "--connect".to_owned();
        let path: std::path::PathBuf = (&args[1]).into();
        let id = path
            .file_stem()
            .map(|p| p.to_str().unwrap_or(""))
            .unwrap_or("")
            .to_owned();
        args[1] = id;
    }
    if args.is_empty() {
        std::thread::spawn(move || check_zombie());
        crate::common::check_software_update();
        frame.event_handler(UI {});
        frame.sciter_handler(UIHostHandler {});
        page = "index.html";
        // Start pulse audio local server.
        #[cfg(target_os = "linux")]
        std::thread::spawn(crate::ipc::start_pa);
    } else if args[0] == "--install" {
        frame.event_handler(UI {});
        frame.sciter_handler(UIHostHandler {});
        page = "install.html";
    } else if args[0] == "--cm" {
        frame.register_behavior("connection-manager", move || {
            Box::new(cm::SciterConnectionManager::new())
        });
        page = "cm.html";
        *cm::HIDE_CM.lock().unwrap() = crate::ipc::get_config("hide_cm")
            .ok()
            .flatten()
            .unwrap_or_default()
            == "true";
    } else if (args[0] == "--connect"
        || args[0] == "--file-transfer"
        || args[0] == "--port-forward"
        || args[0] == "--rdp")
        && args.len() > 1
    {
        #[cfg(windows)]
        {
            let hw = frame.get_host().get_hwnd();
            crate::platform::windows::enable_lowlevel_keyboard(hw as _);
        }
        let mut iter = args.iter();
        let Some(cmd) = iter.next() else {
            log::error!("Failed to get cmd arg");
            return;
        };
        let cmd = cmd.to_owned();
        let Some(id) = iter.next() else {
            log::error!("Failed to get id arg");
            return;
        };
        let id = id.to_owned();
        let pass = iter.next().unwrap_or(&"".to_owned()).clone();
        let args: Vec<String> = iter.map(|x| x.clone()).collect();
        frame.set_title(&id);
        frame.register_behavior("native-remote", move || {
            let handler =
                remote::SciterSession::new(cmd.clone(), id.clone(), pass.clone(), args.clone());
            #[cfg(not(feature = "flutter"))]
            {
                *CUR_SESSION.lock().unwrap() = Some(handler.inner());
            }
            Box::new(handler)
        });
        page = "remote.html";
    } else {
        log::error!("Wrong command: {:?}", args);
        return;
    }
    #[cfg(feature = "inline")]
    {
        let html = if page == "index.html" {
            inline::get_index()
        } else if page == "cm.html" {
            inline::get_cm()
        } else if page == "install.html" {
            inline::get_install()
        } else {
            inline::get_remote()
        };
        frame.load_html(html.as_bytes(), Some(page));
    }
    #[cfg(not(feature = "inline"))]
    frame.load_file(&format!(
        "file://{}/src/ui/{}",
        std::env::current_dir()
            .map(|c| c.display().to_string())
            .unwrap_or("".to_owned()),
        page
    ));
    let hide_cm = *cm::HIDE_CM.lock().unwrap();
    if !args.is_empty() && args[0] == "--cm" && hide_cm {
        // run_app calls expand(show) + run_loop, we use collapse(hide) + run_loop instead to create a hidden window
        frame.collapse(true);
        frame.run_loop();
        return;
    }
    frame.run_app();
}

struct UI {}

impl UI {
    fn recent_sessions_updated(&self) -> bool {
        recent_sessions_updated()
    }

    fn get_id(&self) -> String {
        ipc::get_id()
    }

    fn temporary_password(&mut self) -> String {
        temporary_password()
    }

    fn update_temporary_password(&self) {
        update_temporary_password()
    }

    fn set_permanent_password(&self, password: String) {
        let _ = set_permanent_password_with_result(password);
    }

    fn is_local_permanent_password_set(&self) -> bool {
        is_local_permanent_password_set()
    }

    fn is_permanent_password_set(&self) -> bool {
        is_permanent_password_set()
    }

    fn get_remote_id(&mut self) -> String {
        LocalConfig::get_remote_id()
    }

    fn set_remote_id(&mut self, id: String) {
        LocalConfig::set_remote_id(&id);
    }

    fn goto_install(&mut self) {
        goto_install();
    }

    fn install_me(&mut self, _options: String, _path: String) {
        install_me(_options, _path, false, false);
    }

    fn update_me(&self, _path: String) {
        update_me(_path);
    }

    fn run_without_install(&self) {
        run_without_install();
    }

    fn show_run_without_install(&self) -> bool {
        show_run_without_install()
    }

    fn get_license(&self) -> String {
        get_license()
    }

    fn get_option(&self, key: String) -> String {
        get_option(key)
    }

    fn get_local_option(&self, key: String) -> String {
        get_local_option(key)
    }

    fn set_local_option(&self, key: String, value: String) {
        set_local_option(key, value);
    }

    fn peer_has_password(&self, id: String) -> bool {
        peer_has_password(id)
    }

    fn forget_password(&self, id: String) {
        forget_password(id)
    }

    fn get_peer_option(&self, id: String, name: String) -> String {
        get_peer_option(id, name)
    }

    fn set_peer_option(&self, id: String, name: String, value: String) {
        set_peer_option(id, name, value)
    }

    fn using_public_server(&self) -> bool {
        crate::using_public_server()
    }

    fn is_incoming_only(&self) -> bool {
        hbb_common::config::is_incoming_only()
    }

    pub fn is_outgoing_only(&self) -> bool {
        hbb_common::config::is_outgoing_only()
    }

    pub fn is_custom_client(&self) -> bool {
        crate::common::is_custom_client()
    }

    pub fn is_disable_settings(&self) -> bool {
        hbb_common::config::is_disable_settings()
    }

    pub fn is_disable_account(&self) -> bool {
        hbb_common::config::is_disable_account()
    }

    pub fn is_disable_installation(&self) -> bool {
        hbb_common::config::is_disable_installation()
    }

    pub fn is_disable_ab(&self) -> bool {
        hbb_common::config::is_disable_ab()
    }

    fn get_options(&self) -> Value {
        let hashmap: HashMap<String, String> =
            serde_json::from_str(&get_options()).unwrap_or_default();
        let mut m = Value::map();
        for (k, v) in hashmap {
            m.set_item(k, v);
        }
        m
    }

    fn is_valid_ip_rule(&self, rule: String) -> bool {
        let Some((address, prefix)) = rule.split_once('/') else {
            return rule.parse::<IpAddr>().is_ok();
        };
        // IpCidr alone also accepts abbreviated IPv4 and dotted masks.
        address.parse::<IpAddr>().is_ok()
            && prefix.parse::<u8>().is_ok()
            && IpCidr::is_ip_cidr(&rule)
    }

    fn test_if_valid_server(&self, host: String, test_with_proxy: bool) -> String {
        test_if_valid_server(host, test_with_proxy)
    }

    fn get_sound_inputs(&self) -> Value {
        Value::from_iter(get_sound_inputs())
    }

    fn set_options(&self, v: Value) {
        let mut m = HashMap::new();
        for (k, v) in v.items() {
            if let Some(k) = k.as_string() {
                if let Some(v) = v.as_string() {
                    if !v.is_empty() {
                        m.insert(k, v);
                    }
                }
            }
        }
        set_options(m);
    }

    fn set_option(&self, key: String, value: String) {
        set_option(key, value);
    }

    fn install_path(&mut self) -> String {
        install_path()
    }

    fn install_options(&self) -> String {
        install_options()
    }

    fn get_socks(&self) -> Value {
        Value::from_iter(get_socks())
    }

    fn set_socks(&self, proxy: String, username: String, password: String) {
        set_socks(proxy, username, password)
    }

    fn is_installed(&self) -> bool {
        is_installed()
    }

    fn get_supported_privacy_mode_impls(&self) -> String {
        serde_json::to_string(&crate::privacy_mode::get_supported_privacy_mode_impl())
            .unwrap_or_default()
    }

    fn is_root(&self) -> bool {
        is_root()
    }

    fn is_release(&self) -> bool {
        #[cfg(not(debug_assertions))]
        return true;
        #[cfg(debug_assertions)]
        return false;
    }

    fn is_share_rdp(&self) -> bool {
        is_share_rdp()
    }

    fn set_share_rdp(&self, _enable: bool) {
        set_share_rdp(_enable);
    }

    fn is_installed_lower_version(&self) -> bool {
        is_installed_lower_version()
    }

    fn closing(&mut self, x: i32, y: i32, w: i32, h: i32) {
        crate::server::input_service::fix_key_down_timeout_at_exit();
        LocalConfig::set_size(x, y, w, h);
    }

    fn get_size(&mut self) -> Value {
        let s = LocalConfig::get_size();
        let mut v = Vec::new();
        v.push(s.0);
        v.push(s.1);
        v.push(s.2);
        v.push(s.3);
        Value::from_iter(v)
    }

    fn get_mouse_time(&self) -> f64 {
        get_mouse_time()
    }

    fn check_mouse_time(&self) {
        check_mouse_time()
    }

    fn get_connect_status(&mut self) -> Value {
        let mut v = Value::array(0);
        let x = get_connect_status();
        v.push(x.status_num);
        v.push(x.key_confirmed);
        v.push(x.id);
        v
    }

    #[inline]
    fn get_peer_value(id: String, p: PeerConfig) -> Value {
        let values = vec![
            id,
            p.info.username.clone(),
            p.info.hostname.clone(),
            p.info.platform.clone(),
            p.options.get("alias").unwrap_or(&"".to_owned()).to_owned(),
        ];
        Value::from_iter(values)
    }

    fn get_peer(&self, id: String) -> Value {
        let c = get_peer(id.clone());
        Self::get_peer_value(id, c)
    }

    fn get_fav(&self) -> Value {
        Value::from_iter(get_fav())
    }

    fn store_fav(&self, fav: Value) {
        let mut tmp = vec![];
        fav.values().for_each(|v| {
            if let Some(v) = v.as_string() {
                if !v.is_empty() {
                    tmp.push(v);
                }
            }
        });
        store_fav(tmp);
    }

    fn get_recent_sessions(&mut self) -> Value {
        // to-do: limit number of recent sessions, and remove old peer file
        let peers: Vec<Value> = PeerConfig::peers(None)
            .drain(..)
            .map(|p| Self::get_peer_value(p.0, p.2))
            .collect();
        Value::from_iter(peers)
    }

    fn get_icon(&mut self) -> String {
        get_icon()
    }

    fn remove_peer(&mut self, id: String) {
        PeerConfig::remove(&id);
    }

    fn remove_discovered(&mut self, id: String) {
        remove_discovered(id);
    }

    fn send_wol(&mut self, id: String) {
        crate::lan::send_wol(id)
    }

    fn new_remote(&mut self, id: String, remote_type: String, force_relay: bool) {
        new_remote(id, remote_type, force_relay)
    }

    fn is_process_trusted(&mut self, _prompt: bool) -> bool {
        is_process_trusted(_prompt)
    }

    fn is_can_screen_recording(&mut self, _prompt: bool) -> bool {
        is_can_screen_recording(_prompt)
    }

    fn is_installed_daemon(&mut self, _prompt: bool) -> bool {
        is_installed_daemon(_prompt)
    }

    fn get_error(&mut self) -> String {
        get_error()
    }

    fn is_login_wayland(&mut self) -> bool {
        is_login_wayland()
    }

    fn current_is_wayland(&mut self) -> bool {
        current_is_wayland()
    }

    fn get_software_update_url(&self) -> String {
        crate::SOFTWARE_UPDATE_URL.lock().unwrap().clone()
    }

    fn get_new_version(&self) -> String {
        get_new_version()
    }

    fn get_version(&self) -> String {
        get_version()
    }

    fn get_fingerprint(&self) -> String {
        get_fingerprint()
    }

    fn get_app_name(&self) -> String {
        get_app_name()
    }

    fn get_software_ext(&self) -> String {
        #[cfg(windows)]
        let p = "exe";
        #[cfg(target_os = "macos")]
        let p = "dmg";
        #[cfg(target_os = "linux")]
        let p = "deb";
        p.to_owned()
    }

    fn get_software_store_path(&self) -> String {
        let mut p = std::env::temp_dir();
        let name = crate::SOFTWARE_UPDATE_URL
            .lock()
            .unwrap()
            .split("/")
            .last()
            .map(|x| x.to_owned())
            .unwrap_or(crate::get_app_name());
        p.push(name);
        format!("{}.{}", p.to_string_lossy(), self.get_software_ext())
    }

    fn create_shortcut(&self, _id: String) {
        #[cfg(windows)]
        create_shortcut(_id)
    }

    fn discover(&self) {
        std::thread::spawn(move || {
            allow_err!(crate::lan::discover());
        });
    }

    fn get_lan_peers(&self) -> String {
        // let peers = get_lan_peers()
        //     .into_iter()
        //     .map(|mut peer| {
        //         (
        //             peer.remove("id").unwrap_or_default(),
        //             peer.remove("username").unwrap_or_default(),
        //             peer.remove("hostname").unwrap_or_default(),
        //             peer.remove("platform").unwrap_or_default(),
        //         )
        //     })
        //     .collect::<Vec<(String, String, String, String)>>();
        serde_json::to_string(&get_lan_peers()).unwrap_or_default()
    }

    fn get_uuid(&self) -> String {
        get_uuid()
    }

    fn open_url(&self, url: String) {
        #[cfg(windows)]
        let p = "explorer";
        #[cfg(target_os = "macos")]
        let p = "open";
        #[cfg(target_os = "linux")]
        let p = if std::path::Path::new("/usr/bin/firefox").exists() {
            "firefox"
        } else {
            "xdg-open"
        };
        allow_err!(std::process::Command::new(p).arg(url).spawn());
    }

    fn change_id(&self, id: String) {
        reset_async_job_status();
        let old_id = self.get_id();
        change_id_shared(id, old_id);
    }

    fn http_request(&self, url: String, method: String, body: Option<String>, header: String) {
        http_request(url, method, body, header)
    }

    fn post_request(&self, url: String, body: String, header: String) {
        post_request(url, body, header)
    }

    fn is_ok_change_id(&self) -> bool {
        hbb_common::machine_uid::get().is_ok()
    }

    fn get_async_job_status(&self) -> String {
        get_async_job_status()
    }

    fn get_http_status(&self, url: String) -> Option<String> {
        get_async_http_status(url)
    }

    fn t(&self, name: String) -> String {
        crate::client::translate(name)
    }

    fn is_xfce(&self) -> bool {
        crate::platform::is_xfce()
    }

    fn get_api_server(&self) -> String {
        get_api_server()
    }

    fn has_hwcodec(&self) -> bool {
        has_hwcodec()
    }

    fn has_vram(&self) -> bool {
        has_vram()
    }

    fn get_langs(&self) -> String {
        get_langs()
    }

    fn video_save_directory(&self, root: bool) -> String {
        video_save_directory(root)
    }

    fn handle_relay_id(&self, id: String) -> String {
        handle_relay_id(&id).to_owned()
    }

    fn get_login_device_info(&self) -> String {
        get_login_device_info_json()
    }

    fn support_remove_wallpaper(&self) -> bool {
        support_remove_wallpaper()
    }

    fn has_valid_2fa(&self) -> bool {
        has_valid_2fa()
    }

    fn generate2fa(&self) -> String {
        generate2fa()
    }

    pub fn verify2fa(&self, code: String) -> bool {
        verify2fa(code)
    }

    fn verify_login(&self, raw: String, id: String) -> bool {
        crate::verify_login(&raw, &id)
    }

    fn generate_2fa_img_src(&self, data: String) -> String {
        let v = qrcode_generator::to_png_to_vec(data, qrcode_generator::QrCodeEcc::Low, 128)
            .unwrap_or_default();
        let s = hbb_common::sodiumoxide::base64::encode(
            v,
            hbb_common::sodiumoxide::base64::Variant::Original,
        );
        format!("data:image/png;base64,{s}")
    }

    pub fn check_hwcodec(&self) {
        check_hwcodec()
    }

    fn is_option_fixed(&self, key: String) -> bool {
        crate::ui_interface::is_option_fixed(&key)
    }

    fn get_builtin_option(&self, key: String) -> String {
        crate::ui_interface::get_builtin_option(&key)
    }

    fn is_remote_modify_enabled_by_control_permissions(&self) -> String {
        match crate::ui_interface::is_remote_modify_enabled_by_control_permissions() {
            Some(true) => "true",
            Some(false) => "false",
            None => "",
        }
        .to_string()
    }
}

impl sciter::EventHandler for UI {
    sciter::dispatch_script_call! {
        fn t(String);
        fn get_api_server();
        fn is_xfce();
        fn using_public_server();
        fn is_custom_client();
        fn is_outgoing_only();
        fn is_incoming_only();
        fn is_disable_settings();
        fn is_disable_account();
        fn is_disable_installation();
        fn is_disable_ab();
        fn get_id();
        fn temporary_password();
        fn update_temporary_password();
        fn set_permanent_password(String);
        fn is_local_permanent_password_set();
        fn is_permanent_password_set();
        fn get_remote_id();
        fn set_remote_id(String);
        fn closing(i32, i32, i32, i32);
        fn get_size();
        fn new_remote(String, String, bool);
        fn send_wol(String);
        fn remove_peer(String);
        fn remove_discovered(String);
        fn get_connect_status();
        fn get_mouse_time();
        fn check_mouse_time();
        fn get_recent_sessions();
        fn get_peer(String);
        fn get_fav();
        fn store_fav(Value);
        fn recent_sessions_updated();
        fn get_icon();
        fn install_me(String, String);
        fn is_installed();
        fn get_supported_privacy_mode_impls();
        fn is_root();
        fn is_release();
        fn set_socks(String, String, String);
        fn get_socks();
        fn is_share_rdp();
        fn set_share_rdp(bool);
        fn is_installed_lower_version();
        fn install_path();
        fn install_options();
        fn goto_install();
        fn is_process_trusted(bool);
        fn is_can_screen_recording(bool);
        fn is_installed_daemon(bool);
        fn get_error();
        fn is_login_wayland();
        fn current_is_wayland();
        fn get_options();
        fn get_option(String);
        fn get_local_option(String);
        fn set_local_option(String, String);
        fn get_peer_option(String, String);
        fn peer_has_password(String);
        fn forget_password(String);
        fn set_peer_option(String, String, String);
        fn get_license();
        fn is_valid_ip_rule(String);
        fn test_if_valid_server(String, bool);
        fn get_sound_inputs();
        fn set_options(Value);
        fn set_option(String, String);
        fn get_software_update_url();
        fn get_new_version();
        fn get_version();
        fn get_fingerprint();
        fn update_me(String);
        fn show_run_without_install();
        fn run_without_install();
        fn get_app_name();
        fn get_software_store_path();
        fn get_software_ext();
        fn open_url(String);
        fn change_id(String);
        fn get_async_job_status();
        fn post_request(String, String, String);
        fn is_ok_change_id();
        fn create_shortcut(String);
        fn discover();
        fn get_lan_peers();
        fn get_uuid();
        fn has_hwcodec();
        fn has_vram();
        fn get_langs();
        fn video_save_directory(bool);
        fn handle_relay_id(String);
        fn get_login_device_info();
        fn support_remove_wallpaper();
        fn has_valid_2fa();
        fn generate2fa();
        fn generate_2fa_img_src(String);
        fn verify2fa(String);
        fn check_hwcodec();
        fn verify_login(String, String);
        fn is_option_fixed(String);
        fn get_builtin_option(String);
        fn is_remote_modify_enabled_by_control_permissions();
    }
}

impl sciter::host::HostHandler for UIHostHandler {
    fn on_graphics_critical_failure(&mut self) {
        log::error!("Critical rendering error: e.g. DirectX gfx driver error. Most probably bad gfx drivers.");
    }
}

#[cfg(not(target_os = "linux"))]
fn get_sound_inputs() -> Vec<String> {
    let mut out = Vec::new();
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    if let Ok(devices) = host.devices() {
        for device in devices {
            if device.default_input_config().is_err() {
                continue;
            }
            if let Ok(name) = device.name() {
                out.push(name);
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn get_sound_inputs() -> Vec<String> {
    crate::platform::linux::get_pa_sources()
        .drain(..)
        .map(|x| x.1)
        .collect()
}

// sacrifice some memory
pub fn value_crash_workaround(values: &[Value]) -> Arc<Vec<Value>> {
    let persist = Arc::new(values.to_vec());
    STUPID_VALUES.lock().unwrap().push(persist.clone());
    persist
}

pub fn get_icon() -> String {
    // 128x128
    #[cfg(target_os = "macos")]
    // 128x128 on 160x160 canvas, then shrink to 128, mac looks better with padding
    {
        "data:image/png;base64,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".into()
    }
    #[cfg(not(target_os = "macos"))] // 128x128 no padding
    {
        "data:image/png;base64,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".into()
    }
}

#[cfg(test)]
mod tests {
    use super::UI;

    #[test]
    fn ip_list_accepts_only_complete_addresses_and_valid_prefixes() {
        let ui = UI {};
        for rule in ["0.0.0.0/0", "::/0", "::ffff:192.0.2.0/120"] {
            assert!(ui.is_valid_ip_rule(rule.into()), "{rule}");
        }
        for rule in ["192", "192/8", "192.0.2.7/33", "2001:db8:::1", "::/129"] {
            assert!(!ui.is_valid_ip_rule(rule.into()), "{rule}");
        }
    }
}
