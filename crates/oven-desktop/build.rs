fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=package/Oven.ico");
        println!("cargo:rerun-if-changed=package/windows.rc");
        embed_resource::compile(
            "package/windows.rc",
            embed_resource::ParamsIncludeDirs(["package"]),
        )
        .manifest_required()
        .expect("failed to embed the Oven icon");
    }
}
