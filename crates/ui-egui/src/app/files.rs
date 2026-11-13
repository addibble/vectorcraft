use super::{VectorcraftApp, io, place};
use crate::services::{Inbox, OpenArrival};
use crate::state;
use craft::host::{Host, PendingPick, PickKind};

impl VectorcraftApp {
    /// The oldest pick the file service has not answered, the one on screen.
    fn pending_pick(&self) -> Option<PendingPick> {
        Host::try_of_ctx(self.ui_ctx.as_ref()?)?.files().pending_pick()
    }

    /// A file dialog is open off the UI thread: what asked for it runs when it answers.
    pub fn file_dialog_open(&self) -> bool {
        self.pending_pick().is_some()
    }

    /// A file dialog is open as a sheet on the window: nothing closes or quits until it answers.
    pub fn file_sheet_open(&self) -> bool {
        self.pending_pick().is_some_and(|p| p.sheet)
    }

    /// The kind of dialog open (`ui.inspect`'s `fileDialog`).
    pub(crate) fn file_dialog_kind(&self) -> Option<&'static str> {
        let PendingPick { request, .. } = self.pending_pick()?;
        Some(match request.kind {
            _ if request.purpose == "place" => "place",
            PickKind::Open | PickKind::OpenMany => "open",
            PickKind::Save => "save",
            PickKind::Folder => "folder",
        })
    }

    pub(crate) fn drain_inbox(&mut self) {
        if self.session.plugin_calls_open() {
            return;
        }
        fn take(q: Option<&Inbox>) -> Vec<OpenArrival> {
            q.map(|q| std::mem::take(&mut *q.lock().unwrap_or_else(|e| e.into_inner()))).unwrap_or_default()
        }
        // The page's script is automation.
        let mut arrived: Vec<_> = take(self.services.inbox.as_ref()).into_iter().map(|f| (f, false)).collect();
        arrived.extend(take(self.services.page_inbox.as_ref()).into_iter().map(|f| (f, true)));
        for (OpenArrival { name, bytes, title, path }, automated) in arrived {
            // A file that isn't a document (a library, a script, presets) is read from its bytes:
            // the host's name for it is no path VectorCraft can read.
            let path = path.filter(|_| io::opens_as(&name).is_none());
            crate::file_asks::as_automated(self, automated, |app| {
                let before: Vec<u64> = app.session.documents().iter().map(|d| d.uid).collect();
                // The title names the document the file opened as, when it opened one now (not a
                // library, nor a PDF's pages still to pick).
                if io::open_bytes_reporting_at(app, &name, &bytes, path)
                    && let Some(title) = title.filter(|_| app.session.active().is_some_and(|d| !before.contains(&d.uid)))
                {
                    app.title_active(title);
                }
            });
        }
        place::drain(self);
    }

    /// Show `title` on the active document's tab in place of its name, while the name stays what
    /// it is now ([`state::HostTitle`]).
    fn title_active(&mut self, title: String) {
        let Some(d) = self.session.active() else { return };
        let (uid, name) = (d.uid, d.title());
        let open: Vec<u64> = self.session.documents().iter().map(|d| d.uid).collect();
        self.ui.host_titles.retain(|t| t.uid != uid && open.contains(&t.uid));
        self.ui.host_titles.push(state::HostTitle { uid, name, title });
    }
}
