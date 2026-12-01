use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;
pub(crate) struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes:&'static [u8]=match path{
   "logout-01"=>include_bytes!("../assets/hugeicons/logout-01.svg"),
   "account-user"=>include_bytes!("../assets/hugeicons/account-user.svg"),
   "play"=>include_bytes!("../assets/hugeicons/play.svg"),
   "package"=>include_bytes!("../assets/hugeicons/package.svg"),
   "square"=>include_bytes!("../assets/hugeicons/square.svg"),
   "cancel-01"=>include_bytes!("../assets/hugeicons/cancel-01.svg"),
   "window-maximize"=>include_bytes!("../assets/hugeicons/window-maximize.svg"),
   "window-restore"=>include_bytes!("../assets/hugeicons/window-restore.svg"),
   "dashboard"=>include_bytes!("../assets/hugeicons/dashboard.svg"),
   "home"=>include_bytes!("../assets/hugeicons/home.svg"),
   "info-circle"=>include_bytes!("../assets/hugeicons/info-circle.svg"),
   "mongster-glyph"=>include_bytes!("../assets/app-icon/mongster-glyph.svg"),
   "filter-eq"=>include_bytes!("../assets/hugeicons/filter-eq.svg"),
   "filter-ne"=>include_bytes!("../assets/hugeicons/filter-ne.svg"),
   "filter-gt"=>include_bytes!("../assets/hugeicons/filter-gt.svg"),
   "filter-gte"=>include_bytes!("../assets/hugeicons/filter-gte.svg"),
   "filter-lt"=>include_bytes!("../assets/hugeicons/filter-lt.svg"),
   "filter-lte"=>include_bytes!("../assets/hugeicons/filter-lte.svg"),
   "filter-contains"=>include_bytes!("../assets/hugeicons/filter-contains.svg"),
   "filter-starts"=>include_bytes!("../assets/hugeicons/filter-starts.svg"),
   "filter-empty"=>include_bytes!("../assets/hugeicons/filter-empty.svg"),
   "filter-nonempty"=>include_bytes!("../assets/hugeicons/filter-nonempty.svg"),
   "file"=>include_bytes!("../assets/hugeicons/file.svg"),
   "check-circle"=>include_bytes!("../assets/hugeicons/check-circle.svg"),
   // Tab status check.
   "circle-x"=>include_bytes!("../assets/hugeicons/circle-x.svg"),
   "plus"=>include_bytes!("../assets/plus.svg"),
   "response-copy"=>include_bytes!("../assets/hugeicons/response-copy.svg"),
   "close"=>include_bytes!("../assets/close.svg"),
   "sidebar"=>include_bytes!("../assets/sidebar.svg"),
   // The sidebar toggle mirrored, for the right panel.
   "search"=>include_bytes!("../assets/search.svg"),
   "chevron-down"=>include_bytes!("../assets/chevron-down.svg"),
   "chevrons-up-down"=>include_bytes!("../assets/chevrons-up-down.svg"),
   "chevron-left"=>include_bytes!("../assets/chevron-left.svg"),
   "chevron-right"=>include_bytes!("../assets/chevron-right.svg"),

   "filter"=>include_bytes!("../assets/filter.svg"),
   "settings"=>include_bytes!("../assets/settings.svg"),
   // Preserve the original Hugeicons caps and joins,
   // at its 1.75 stroke (checks at 2 and 2.25).
   "app-window"=>include_bytes!("../assets/hugeicons/app-window.svg"),
   "check"=>include_bytes!("../assets/hugeicons/check.svg"),
   "check-2"=>include_bytes!("../assets/hugeicons/check-2.svg"),
   "file-add"=>include_bytes!("../assets/hugeicons/file-add.svg"),
   "folder-open"=>include_bytes!("../assets/hugeicons/folder-open.svg"),
   "folder-tree"=>include_bytes!("../assets/hugeicons/folder-tree.svg"),
   "pencil-edit"=>include_bytes!("../assets/hugeicons/pencil-edit.svg"),
   "shield-alert"=>include_bytes!("../assets/hugeicons/shield-alert.svg"),
   "sliders"=>include_bytes!("../assets/hugeicons/sliders.svg"),
   "square-lock"=>include_bytes!("../assets/hugeicons/square-lock.svg"),
   "trash"=>include_bytes!("../assets/hugeicons/trash.svg"),
   "chevron-up"=>include_bytes!("../assets/hugeicons/chevron-up.svg"),
   "loader"=>include_bytes!("../assets/hugeicons/loader.svg"),
   "refresh-cw"=>include_bytes!("../assets/hugeicons/refresh-cw.svg"),
   "eye"=>include_bytes!("../assets/hugeicons/eye.svg"),
   "eye-off"=>include_bytes!("../assets/hugeicons/eye-off.svg"),
   "x"=>include_bytes!("../assets/hugeicons/x.svg"),
   "terminal"=>include_bytes!("../assets/hugeicons/terminal.svg"),
   "clock"=>include_bytes!("../assets/hugeicons/clock.svg"),
   "list-bullet"=>include_bytes!("../assets/hugeicons/list-bullet.svg"),
   "minus-sign"=>include_bytes!("../assets/hugeicons/minus-sign.svg"),
   "undo"=>include_bytes!("../assets/hugeicons/undo.svg"),
   "cloud-upload"=>include_bytes!("../assets/hugeicons/cloud-upload.svg"),
   "download"=>include_bytes!("../assets/hugeicons/download.svg"),
   "fold-vertical"=>include_bytes!("../assets/hugeicons/fold-vertical.svg"),
   // Settings rail, rows and page actions.
   "palette"=>include_bytes!("../assets/hugeicons/palette.svg"),
   _=>return Ok(icon_body(path).map(|body|Cow::Owned(format!("<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='1.6' stroke-linecap='round' stroke-linejoin='round'>{body}</svg>").into_bytes())))
  };
        Ok(Some(Cow::Borrowed(bytes)))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}
fn icon_body(path: &str) -> Option<&'static str> {
    Some(match path {
        "circle-alert" => "<circle cx='12' cy='12' r='9'/><path d='M12 7v6m0 4h.01'/>",
        "refresh" => {
            "<path d='M20 7v5h-5M4 17v-5h5'/><path d='M6 6a8 8 0 0 1 13 2l1 4M4 12l1 4a8 8 0 0 0 13 2'/>"
        }
        "plus" => "<path d='M12 5v14M5 12h14'/>",
        "close" => "<path d='m7 7 10 10M17 7 7 17'/>",
        // A filled warning triangle with its mark cut out, for a server that
        // could not be opened.
        "alert-triangle" => {
            "<path fill-rule='evenodd' fill='white' stroke='none' d='M10.3 3.9a2 2 0 0 1 3.4 0l8 14A2 2 0 0 1 20 21H4a2 2 0 0 1-1.7-3.1zM10.9 8.5h2.2v5.5h-2.2zM10.9 15.6h2.2v2.2h-2.2z'/>"
        }
        "braces" => {
            "<path d='M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2 2 2 0 0 1 2 2v5a2 2 0 0 0 2 2h1M16 21h1a2 2 0 0 0 2-2v-5a2 2 0 0 1 2-2 2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1'/>"
        }
        "star" => {
            "<path d='m12 3 2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z'/>"
        }
        "more-horizontal" => {
            "<circle cx='5' cy='12' r='1' fill='white'/><circle cx='12' cy='12' r='1' fill='white'/><circle cx='19' cy='12' r='1' fill='white'/>"
        }
        // A plug for Connect, and a box with an arrow leaving it for In New Window.
        "plug" => "<path d='M9 2v5M15 2v5M6 7h12v4a6 6 0 0 1-12 0zM12 17v5'/>",
        "external-link" => {
            "<path d='M14 4h6v6M20 4l-9 9M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4'/>"
        }
        "grip-vertical" => {
            "<circle cx='9' cy='5' r='1'/><circle cx='9' cy='12' r='1'/><circle cx='9' cy='19' r='1'/><circle cx='15' cy='5' r='1'/><circle cx='15' cy='12' r='1'/><circle cx='15' cy='19' r='1'/>"
        }
        "sidebar" => "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M9 4v16'/>",
        // The sidebar button: an arrow toward the panel closes it, away
        // from it opens it.
        "sidebar-close" => {
            "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M9 4v16'/><path d='m16 15-3-3 3-3'/>"
        }
        "sidebar-open" => {
            "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M9 4v16'/><path d='m13 9 3 3-3 3'/>"
        }
        "split-right" => "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M12 4v16'/>",
        "split-down" => "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M3 12h18'/>",
        "search" => "<circle cx='10.5' cy='10.5' r='6.5'/><path d='m16 16 4.5 4.5'/>",
        "folder" => {
            "<path d='M3 8V6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z'/>"
        }
        "chevron-down" => "<path d='m7 10 5 5 5-5'/>",
        "chevron-right" => "<path d='m10 7 5 5-5 5'/>",
        "chat" => {
            "<path d='M21 11.5a8.5 8.5 0 0 1-8.5 8.5H4l-1 1v-9.5A8.5 8.5 0 0 1 11.5 3h1A8.5 8.5 0 0 1 21 11.5Z'/><path d='M8 10h8M8 14h5'/>"
        }
        "arrow-up" => "<path d='M12 19V5m-6 6 6-6 6 6'/>",
        "arrow-down" => "<path d='M12 5v14m-6-6 6 6 6-6'/>",
        "stop" => "<rect x='6' y='6' width='12' height='12' rx='2' fill='white' stroke='none'/>",
        "lock" => {
            "<rect x='5' y='10' width='14' height='11' rx='3'/><path d='M8 10V7a4 4 0 0 1 8 0v3'/>"
        }
        "open-folder" => {
            "<path d='M3 8V6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v3M3 8v10a2 2 0 0 0 2 2h13l4-8H7l-4 8'/>"
        }
        // Hugeicons ArrowUp01 with a 2.25 stroke.
        "send" => "<path d='M18 15s-4.42-6-6-6-6 6-6 6' stroke-width='2.25'/>",
        "git-branch" => {
            "<path d='M7 19h6c2.83 0 4.24 0 5.12-.88C19 17.24 19 15.83 19 13v-3m0 0c.7 0 2.01 1.99 2.5 2.5M19 10c-.7 0-2.01 1.99-2.5 2.5M5 7v10' stroke-width='1.75'/><circle cx='5' cy='5' r='2' stroke-width='1.75'/><circle cx='19' cy='5' r='2' stroke-width='1.75'/><circle cx='5' cy='19' r='2' stroke-width='1.75'/>"
        }
        // ContextMeter's empty 14px ring (radius 6, stroke 2) on a 24 grid.
        "context-ring" => "<circle cx='12' cy='12' r='10.29' stroke-width='3.43'/>",
        "window" => "<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M3 9h18'/>",
        // Lucide Maximize2, Shield and Pencil.
        "maximize-2" => "<path d='M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7'/>",
        "shield" => {
            "<path d='M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z'/>"
        }
        "pencil" => {
            "<path d='M21.17 6.81a1 1 0 0 0-3.98-3.98L3.84 16.17a2 2 0 0 0-.5.83l-1.32 4.35a.5.5 0 0 0 .62.62l4.35-1.32a2 2 0 0 0 .83-.5zM15 5l4 4'/>"
        }
        "copy" => {
            "<path d='M14 4H6a2 2 0 0 0-2 2v8'/><rect x='8' y='8' width='12' height='12' rx='2'/>"
        }
        "code" => "<path d='m8 7-5 5 5 5m8-10 5 5-5 5m-3-14-2 18'/>",
        "minus" => "<path d='M6 12h12'/>",
        // The classic tree, after Compass's: a server rack, the monitor of an
        // open server, a database cylinder, a collection's dashed folder and
        // the solid one of the collection on screen, and filled carets.
        "db-server" => {
            "<rect x='4' y='4' width='16' height='7' rx='1.5'/><rect x='4' y='13' width='16' height='7' rx='1.5'/><path d='M8 7.5h.01M8 16.5h.01' stroke-width='2.2'/>"
        }
        "db-server-open" => {
            "<rect x='3' y='4' width='18' height='12' rx='1.5'/><path d='M8 20h8M12 16v4'/>"
        }
        "db-database" => {
            "<ellipse cx='12' cy='5.5' rx='7' ry='2.5' fill='white'/><path d='M5 5.5v13c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5v-13M5 12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5'/>"
        }
        // Hugeicons' TableIcon: a collection is a table of documents. The
        // collection on screen fills its header row.
        "db-collection" => {
            "<path d='M2.5 12c0-4.48 0-6.72 1.39-8.11C5.28 2.5 7.52 2.5 12 2.5s6.72 0 8.11 1.39C21.5 5.28 21.5 7.52 21.5 12s0 6.72-1.39 8.11C18.72 21.5 16.48 21.5 12 21.5s-6.72 0-8.11-1.39C2.5 18.72 2.5 16.48 2.5 12Z'/><path d='M2.5 9h19M2.5 15h19M9 9v12.5'/>"
        }
        "db-collection-open" => {
            "<path d='M2.5 12c0-4.48 0-6.72 1.39-8.11C5.28 2.5 7.52 2.5 12 2.5s6.72 0 8.11 1.39C21.5 5.28 21.5 7.52 21.5 12s0 6.72-1.39 8.11C18.72 21.5 16.48 21.5 12 21.5s-6.72 0-8.11-1.39C2.5 18.72 2.5 16.48 2.5 12Z'/><path d='M2.5 9V7.5c0-2.5.5-3.6 1.4-4.2C5.2 2.5 7.5 2.5 12 2.5s6.8 0 8.1.8c.9.6 1.4 1.7 1.4 4.2V9Z' fill='white'/><path d='M2.5 15h19M9 9v12.5'/>"
        }
        // Mongster's folders (System, Collections, Indexes, Functions, Users),
        // Compass's dashed folder, solid once open.
        "db-folder" => {
            "<path d='M3 7V6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1Z' stroke-dasharray='2.4 2.4'/>"
        }
        "db-folder-open" => {
            "<path d='M3 7V6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1Z' fill='white'/>"
        }
        // An index, Mongster's key, and the folder of a database's functions.
        "db-index" => "<circle cx='8' cy='12' r='4'/><path d='M12 12h9M18 12v3M21 12v2'/>",
        "db-functions" => {
            "<path d='M3 7V6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1Z'/><path d='M10 11c-1 0-1.5.5-1.5 1.5v3m-1-2.5h3m3-1 3 3m0-3-3 3'/>"
        }
        "caret-right" => "<path d='M9 6.5 15.5 12 9 17.5Z' fill='white'/>",
        "caret-down" => "<path d='M6.5 9h11L12 15.5Z' fill='white'/>",
        "pencil-line" => "<path d='M12 20h9M16.5 3.5a2.12 2.12 0 0 1 3 3L9 17l-4 1 1-4Z'/>",
        "circle-dashed" => {
            "<path d='M12 3a9 9 0 0 1 4.5 1.2m3.3 3.3A9 9 0 0 1 21 12m-1.2 4.5a9 9 0 0 1-3.3 3.3M12 21a9 9 0 0 1-4.5-1.2m-3.3-3.3A9 9 0 0 1 3 12m1.2-4.5a9 9 0 0 1 3.3-3.3'/>"
        }
        _ => return None,
    })
}
