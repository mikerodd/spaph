//! Applying rig scripts with snapshot/restore of rig-level state.

use crate::*;

/// Run a rig script. On failure, restore the rig snapshot taken before it ran.
pub(crate) fn apply_rig(rig: &spaph_app::ScriptInfo) -> std::result::Result<(), String> {
    let snapshot = spaph_app::snapshot_rig();
    match run_script(&rig.path, &spaph_config::ParamValues::new()) {
        Ok(()) => {
            spaph_app::performance().set_rig(Some(rig.clone()));
            Ok(())
        }
        Err(message) => {
            let restored = spaph_app::restore_rig(&snapshot);
            if restored.is_empty() {
                Err(message)
            } else {
                Err(format!(
                    "{} (rig restore: {})",
                    message,
                    restored.join("; ")
                ))
            }
        }
    }
}
