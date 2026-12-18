fn main() {
    println!("cargo::rerun-if-changed=web/dist");
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    if release && !std::path::Path::new("web/dist/index.html").is_file() {
        panic!(
            "\n\nThe frontend bundle is missing: web/dist/index.html does not exist.\n\
             Build it first with `pnpm install && pnpm build`, then run the release build again.\n\n"
        );
    }
}
