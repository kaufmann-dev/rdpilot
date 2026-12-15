#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use rdpilot::app::App;

fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RDPILOT_LOG")
                .unwrap_or_else(|_| "warn,rdpilot=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rdpilot could not start: {error}");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("rdpilot could not start")
                .set_description(format!(
                    "{error}\n\nrdpilot needs a graphics driver with Vulkan, Metal, DirectX 12 or OpenGL ES 3."
                ))
                .show();
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("rdpilot-io")
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the bundled icon is a valid PNG");
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rdpilot")
            .with_app_id("rdpilot")
            .with_icon(icon)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0]),
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        // Dithering would add noise to the remote desktop's pixels.
        dithering: false,
        // Ctrl+C, Ctrl+X and Ctrl+V arrive as keys, so they reach the remote computer; the app
        // turns them back into copy, cut and paste for its own text fields.
        clipboard_shortcuts: false,
        ..Default::default()
    };
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.power_preference = wgpu::PowerPreference::LowPower;
    setup.device_descriptor = Arc::new(|adapter| wgpu::DeviceDescriptor {
        label: Some("rdpilot"),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: 8192,
            ..wgpu::Limits::downlevel_webgl2_defaults()
        }
        .using_resolution(adapter.limits()),
        ..Default::default()
    });
    options.wgpu_options.wgpu_setup = setup.into();

    let result = eframe::run_native(
        "rdpilot",
        options,
        Box::new(move |cc| {
            Ok(Box::new(
                App::new(cc, handle, rdpilot::profile::Store::default_location())
                    .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?,
            ))
        }),
    );
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result.map_err(Into::into)
}
