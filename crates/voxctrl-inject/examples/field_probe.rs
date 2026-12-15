//! What VoxCtrl's agent would see of the focused text field. Run it, then
//! click into a field within three seconds:
//!
//!     cargo run -p voxctrl-inject --example field_probe
//!     cargo run -p voxctrl-inject --example field_probe -- "new text"   # also replace it
//!
//! See docs/agents.md, "The text field".

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()))
        .init();
    // As the app does by default (Settings: paste instead of typing).
    voxctrl_inject::set_paste_mode(true);
    voxctrl_inject::prepare_field_reading().await;
    let wait = std::env::var("FIELD_PROBE_WAIT_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
    eprintln!("Reading the focused field in {wait} s…");
    tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    let Some(field) = voxctrl_inject::read_focused_field().await else {
        println!("No readable text field has the focus (see docs/agents.md, \"The text field\").");
        std::process::exit(1);
    };
    println!("text: {:?}\ncursor: {}", field.text, field.cursor);
    if let Some(with) = std::env::args().nth(1) {
        match voxctrl_inject::replace_in_field(&field, None, &with).await {
            Ok(()) => println!("replaced"),
            Err(e) => {
                println!("not replaced: {e:#}");
                std::process::exit(1);
            }
        }
    }
}
