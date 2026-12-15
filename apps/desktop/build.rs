fn main() {
    println!("cargo:rerun-if-changed=assets/aether-icon.png");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_icon();
    }
}

#[cfg(windows)]
fn embed_icon() {
    use image::{
        ExtendedColorType,
        codecs::ico::{IcoEncoder, IcoFrame},
        imageops::FilterType,
    };
    use std::{env, fs, path::PathBuf};
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let icon = out.join("aether.ico");
    let source = image::open("assets/aether-icon.png").expect("read app icon");
    let frames: Vec<_> = [16, 24, 32, 48, 64, 128, 256]
        .into_iter()
        .map(|size| {
            let pixels = source
                .resize_exact(size, size, FilterType::Lanczos3)
                .into_rgba8();
            IcoFrame::as_png(&pixels, size, size, ExtendedColorType::Rgba8)
                .expect("encode icon size")
        })
        .collect();
    IcoEncoder::new(fs::File::create(&icon).unwrap())
        .encode_images(&frames)
        .unwrap();
    let rc = out.join("aether.rc");
    fs::write(
        &rc,
        format!(
            "#pragma code_page(65001)\n1 ICON \"{}\"\n",
            icon.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();
    embed_resource::compile_for(rc, ["aether"], embed_resource::NONE)
        .manifest_required()
        .expect("embed Windows icon");
}
