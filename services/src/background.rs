use crate::prelude::*;

const DEFAULT_SAVE_INTERVAL_MINUTES: u64 = 20;

/// How long to wait between autosaves: the chosen number of minutes from 1 to 60, or the default otherwise.
fn save_interval(chosen_minutes: Option<u64>) -> Duration {
    let minutes = chosen_minutes
        .filter(|minutes| (1..=60).contains(minutes))
        .unwrap_or(DEFAULT_SAVE_INTERVAL_MINUTES);
    Duration::from_secs(60 * minutes)
}

pub(crate) async fn background_tasks(app_handle: AppCtx) {
    println!("Background task started!");

    let mut last_app_data_json = String::new();
    let mut last_project_data_json = String::new();

    loop {
        // --- Determine sleep duration ---
        let interval_duration = save_interval(
            get_state_data::<TaskProxyData>(&app_handle)
                .ok()
                .map(|app_data| app_data.save_interval_minutes),
        );

        // --- Wait for the interval ---
        sleep(interval_duration).await;

        // --- Perform the save ---
        println!("Periodic save: Checking for data changes...");

        if let Err(err) = crate::remote::save_log(&app_handle).await {
            eprintln!("{}", err);
        }

        save_changed(&app_handle, &mut last_app_data_json, &mut last_project_data_json).await;
    }
}

/// Saves the app's data and the open project's when either changed since `last_app` and `last_project` (what each was
/// when last saved here, updated as each is saved).
async fn save_changed(app_handle: &AppCtx, last_app: &mut String, last_project: &mut String) {
    // (Each is read once it's its save's turn, so a save begun earlier, such as the window's closing one, never
    // lands after this one with older data)
    let saved_app = crate::appdata::in_save_order(app_handle, crate::appdata::APPDATA_FILENAME, async {
        let data = get_state_data::<TaskProxyData>(app_handle).ok()?;
        let current_json = crate::common::to_json(&data).ok()?;
        if current_json == *last_app {
            return None;
        }
        println!("App data changed. Attempting to save...");
        Some(save_app_data_to_local_storage(app_handle, &data).await.map(|msg| (msg, current_json)))
    })
    .await;
    match saved_app {
        Some(Ok((msg, current_json))) => {
            println!("{}", msg);
            *last_app = current_json;
        }
        Some(Err(err)) => eprintln!("{}", err),
        None => {}
    }

    let Some(id) = get_state_data::<ProjectData>(app_handle).ok().map(|data| data.id).filter(|id| !id.is_empty()) else {
        return;
    };
    let saved_project = crate::appdata::in_project_save_order(app_handle, &id, async {
        // (Another project opened meanwhile is saved on its own turn, next time)
        let data = get_state_data::<ProjectData>(app_handle).ok().filter(|data| data.id == id)?;
        let current_json = crate::common::to_json(&data).ok()?;
        if current_json == *last_project {
            return None;
        }
        println!("Project data changed. Attempting to save...");
        Some(persist_project_data(data, app_handle).await.map(|msg| (msg, current_json)))
    })
    .await;
    match saved_project {
        Some(Ok((msg, current_json))) => {
            println!("{}", msg);
            *last_project = current_json;
        }
        Some(Err(err)) => eprintln!("{}", err),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An autosave waits for a save of the app's data begun before it and still writing (the window's closing one),
    /// and then writes the data as it is by then: the older save, landing after it, put the older data back on disk.
    #[tokio::test]
    async fn an_autosave_lands_after_an_older_save_with_the_newer_data() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let set_region = |region: &str| {
            let mut data = app.state::<SharedAppData>().lock().unwrap();
            data.is_saved = true;
            data.data.insert(String::from("region"), serde_json::json!(region));
            data.clone()
        };
        let old = set_region("old");
        let older = {
            let app = app.clone();
            async move { save_app_data_to_local_storage(&app, &old).await.map(|_| ()).unwrap() }
        };
        set_region("new");
        let autosave = {
            let app = app.clone();
            async move { save_changed(&app, &mut String::new(), &mut String::new()).await }
        };
        crate::appdata::tests::lands_after_an_older_save(&app, crate::appdata::APPDATA_FILENAME, older, autosave).await;
        assert_eq!(get_app_data_from_local_storage(&app).await.unwrap().data["region"], "new");
    }

    #[test]
    fn the_chosen_save_interval_is_used_from_1_to_60_minutes() {
        assert_eq!(save_interval(Some(1)), Duration::from_secs(60));
        assert_eq!(save_interval(Some(60)), Duration::from_secs(3600));
    }

    #[test]
    fn a_missing_or_out_of_range_save_interval_uses_the_default() {
        let default = Duration::from_secs(60 * DEFAULT_SAVE_INTERVAL_MINUTES);
        assert_eq!(save_interval(None), default);
        assert_eq!(save_interval(Some(0)), default);
        assert_eq!(save_interval(Some(61)), default);
    }
}
