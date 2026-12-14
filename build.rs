fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "RDPilot")
            .set(
                "FileDescription",
                "Fast, sharp RDP client with a built-in MCP server for AI agents",
            )
            .set("OriginalFilename", "rdpilot.exe")
            .set("InternalName", "rdpilot")
            .set("LegalCopyright", "Copyright David Kaufmann");
        res.compile()
            .expect("failed to compile Windows icon and version resources");
    }
}
