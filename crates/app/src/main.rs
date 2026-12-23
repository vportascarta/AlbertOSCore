//! Terminal AlbertOS.

use albertos_ui::MainWindow;
use slint::ComponentHandle;

fn main() -> anyhow::Result<()> {
    MainWindow::new()?.run()?;
    Ok(())
}
