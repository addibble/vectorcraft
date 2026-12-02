# Hosting VectorCraft's web build in a page

A page can run VectorCraft's web build and act as its file system: it opens files in the app, and
it stores what the app saves and exports, which would otherwise be browser downloads. The
messages are the contract every Craft app's web build speaks, from
[`craft-web-host`](https://github.com/storytold/craft-libs/tree/main/crates/web-host)
(storytold/craft-libs#358), with the `vectorcraft:` prefix. VectorCraft's side is
`apps/vectorcraft-web/src/host.rs`, with `channel.rs` carrying the messages VectorCraft adds on the
same transport.

The page command API, `window.vectorcraft` (`apps/vectorcraft-web/src/api.rs`, from
[`craft-web-api`](https://github.com/storytold/craft-libs/tree/main/crates/web-api)), sits beside
these messages and drives the app by its commands.

## Turning it on

Hosting is opt-in. Without either switch, nothing changes: saves and exports download as usual.

- **In a frame:** load the app with `?host=parent` in an `<iframe>` on the page's own origin.
  Messages go through `postMessage`. Only the parent window is heard and answered, and only when
  it is on the same origin: with a parent on another origin, or no parent at all, the app runs
  as if unhosted.
- **In the page's own document:** put `data-host="page"` on the app's canvas
  (`<canvas id="vectorcraft_canvas" data-host="page">`). Messages are `CustomEvent`s of the
  message's type dispatched on the canvas, the fields in `detail`; they don't bubble. If the app
  loses its graphics and starts again, it runs on a new canvas with the same `id` and
  `data-host`, so a page dispatches to `document.getElementById("vectorcraft_canvas")` each time,
  and hears the app's messages with a capturing listener on the document
  (`document.addEventListener("vectorcraft:save", listener, true)`), which hears either canvas.

`?host=parent` wins when both are given.

What changes when the app is hosted, beyond the files:

- The host is told when unsaved changes appear or go away (`vectorcraft:dirty`). VectorCraft doesn't ask before the page is left; guarding that is the host's job.
- With `saveOnClose` (see `vectorcraft:configure`), closing a modified document saves it to the host instead of asking Save Changes, and it closes once the host says the save was stored (`vectorcraft:saved`).
- With `&recovery=parent` as well (`?host=parent&recovery=parent`, or `data-host="page"` with `?recovery=parent`), Data Recovery keeps its copies with the host instead of the browser's local storage. See [Data Recovery kept by the page](#data-recovery-kept-by-the-page).

The contract's messages are `craft-web-host`'s; VectorCraft adds a few of its own and some optional fields to the contract's (`vectorcraft:configure`, `vectorcraft:emptyLink`, the recovery messages, `open`'s `title`, `saved`'s `ok` and `error`). They travel on the same transport and only matter to a host that wants them: a host that never sends one gets the contract's behavior, and an app that never receives one of the contract's messages ignores it.

## Messages

| Type | Direction | Fields | Meaning |
|---|---|---|---|
| `vectorcraft:ready` | app → host | `version`, `appVersion`, `file: false` | the app runs: send a file now |
| `vectorcraft:open` | host → app | `name`, `bytes`, `title?` | open this file; its tab shows `title` |
| `vectorcraft:save` | app → host | `name`, `bytes`, `id`, `saveAs: false` | a file the app would download: store it |
| `vectorcraft:saved` | host → app | `id`, `ok?`, `error?` | the save `id` was stored (`ok` left out or `true`), or couldn't be |
| `vectorcraft:dirty` | app → host | `dirty` | whether any open document has unsaved changes |
| `vectorcraft:failed` | app → host | `error` | the app couldn't start or gave up on its graphics, or a message from the host was refused |
| `vectorcraft:configure` | host → app | `hide`, `hideMenus`, `hideMark`, `saveOnClose`, `saveRecoveredInPlace`, `emptyMessage`, `emptyLink` | fit the app to a host that manages files itself |
| `vectorcraft:emptyLink` | app → host | none | the user clicked the empty window's link |
| `vectorcraft:recoveryWrite` | app → host | `name`, `bytes` | with `recovery=parent`: keep Data Recovery entry `name` |
| `vectorcraft:recoveryRemove` | app → host | `name` | with `recovery=parent`: delete entry `name` |
| `vectorcraft:recoveryEntries` | host → app | `entries` | with `recovery=parent`: the entries the host keeps |
| `vectorcraft:fonts` | host → app | `indexes` | the host's font indexes (RFC-0034), see Fonts below |
| `vectorcraft:fontsListed` | app → host | `families` | the answer to a `fonts` the app took: the families its indexes list now |
| `vectorcraft:taskBar` | host → app | `actions` (array of `{id, label, icon?, when, linked?, enabled?, panel?}`) | host-only: the host page's own buttons on the Contextual Task Bar, for the selections `when` names |
| `vectorcraft:taskBarAction` | app → host | `id`, `selection` (array of numbers) | host-only: the user clicked action `id`, with these objects selected |
| `vectorcraft:panel` | host → app | `id`, `title`, `anchor` (`taskBar` or `dock`), `content` (array of items); or `id` and `close: true` | host-only: a panel the host page fills, drawn with VectorCraft's widgets |
| `vectorcraft:panelEvent` | app → host | `panel`, `id`, `kind` (`click` or `change`), `selection` (array of numbers, a click) or `value` (a change) | host-only: the user clicked a button or changed a field of a host panel |
| `vectorcraft:region` | host → app | `image`, `rect` (`{left, top, right, bottom}`), `overlay` (PNG bytes, optional), `editable` (optional); or `clear: true` | host-only: a box (and a picture over the image) the host page marks on an image |
| `vectorcraft:regionChanged` | app → host | `image`, `rect` | host-only: the user let the region's box go here |
| `vectorcraft:masks` | host → app | `image`; or `clear: true` | host-only: the image's opacity mask shown as two tints over it, its white art red and the rest green, with the part of its frame it leaves empty |
| `vectorcraft:artboardBadges` | host → app | `uid` (optional), `badges` (array of `{artboard, icon?, tooltip}`) | host-only: a small icon on each artboard named, its tooltip on hover |
| `vectorcraft:selection` | app → host | `ids` (array of numbers) | the selected objects changed (the active document's; none with no document open) |

- **Opening.** `bytes` is an `ArrayBuffer` or a `Uint8Array`. VectorCraft reads bytes, so `ready`
  says `file: false`: a `vectorcraft:open` with `file` (a `File` or `Blob`), even beside `bytes`,
  is refused with `vectorcraft:failed`, and one with neither isn't heard. One over 512 MiB, by the
  data's own length, is refused the same way before it is copied into the app, and so is one the
  app hasn't the memory to copy or whose bytes it couldn't read (a `Uint8Array` whose buffer was
  transferred away or shrank past it). An `ArrayBuffer` already transferred away isn't heard. The `name` is
  cleaned of folders and control characters, and its extension chooses how the file is read
  (`.svg`, `.pdf`, `.ai`, `.vectorcraft`, …), so one without a name, or whose name cleans to
  nothing, is refused too. The bridge keeps the first 255 characters of the cleaned name.
  Send a name of at most 255 characters, including its extension, so the app receives it whole.
  With `window.vectorcraft.openFile`, a cleaned name longer than 255 characters opens the document
  untitled even with the preference on. Its first Save asks for a name and a format.
  The file opens as `window.vectorcraft.openFile`
  opens one, as the page's script: what needs the person (installing a plug-in) still waits for
  them. A file that can't be read shows its error in the app; the host isn't told. By default the
  opened document has no file of its own, so its first Save asks for a name and a format. With
  Preferences › File Handling › Save Files Opened by the Host Page Back Under Their Name
  (`hostSaveInPlace`, off by default) on, the document keeps the file's name (without folders),
  and Save posts `vectorcraft:save` under that name in the file's format without asking, as Save
  does for a file opened from disk. A file in a format Save doesn't write (`.png`, `.dxf`, a
  template), a PDF opened in part, or a `.ai` file without VectorCraft's document still asks for a
  name and a format, and one that opened with something left out asks before it is replaced. A
  file whose name another open document already saves under opens untitled. Save of a document
  whose name another open document also saves under asks, suggesting a numbered name
  (`figure-2.svg`) that no open document uses. The app checks the suggestion again after any
  follow-up options or confirmation dialog and asks again if another document took the name.
  An automatic save to the hosting page checks every filename it will write, including companion
  files. If a name is taken or too long, the app stops before writing any files.
  The app compares names as received by the host. It takes the last path component, removes
  control characters, trims surrounding whitespace, and keeps up to 255 characters. Save As
  and Save a Copy still ask. A PDF's pages never open linked in the web build.
- **A tab's title.** `title` (optional, up to 200 characters) is what the document's tab shows in
  place of `name`, such as a project's name `Poster` for a file the host names `Poster v5.vectorcraft`.
  Without it the tab shows the file name with its extension. The title is the tab's alone: the
  document keeps `name`, which saves, exports, Document Info, printing and the questions about the
  file go by, so the host's own names come back to it unchanged. Once the document's name changes
  (Save As) its tab shows the new name. A `title` that isn't such a string is answered
  `vectorcraft:failed`, and the open is not made (when the open itself is also one the contract
  drops, such as bytes that aren't a buffer, only the contract's refusal applies). It is read from
  the same message as the contract's fields: the title of an open is that of the latest
  `vectorcraft:open` heard, so a host sends one message per file and a refused open never gives
  its title to a later one.
- **Saving.** Every file the app would otherwise download comes as `vectorcraft:save`: Save,
  Save As, Save a Copy and exports alike, each under its own name (`logo.vectorcraft`,
  `logo.png`), with `saveAs: false`; the host tells them apart by name. `id` numbers the saves
  since the app started, as a decimal string (`"1"`, `"2"`, …), so an answer can say which one it
  means. A save is done once it is posted: the document counts as saved even if the host later
  fails to store it, unless the host answers (below). With `?host=parent` the bytes come as a
  transferred `ArrayBuffer`. A page script that turns on `window.vectorcraft.captureDownloads(true)` takes
  the files first; those aren't posted.
- **Answering a save.** The contract's `saved {id}` says the host stored save `id`. VectorCraft also
  reads `ok` (left out means `true`) and `error` (optional, up to 1,000 characters, in the user's
  language): `ok: false` says the host couldn't store it. VectorCraft acts on the answer to each
  open document's newest save (Save or Save As; it knows which document each `id` saved, so two
  documents with one file name never take each other's answers): a close waiting for it closes or
  stays open (see [Closing without the Save Changes question](#closing-without-the-save-changes-question)),
  and without a close, `ok: false` counts that document as modified again (`dirty: true` follows)
  and shows `error` in the status line, so the user saves again. Answers to older saves, to
  copies and exports, to an `id` VectorCraft never sent, and `ok: true` without a close, change
  nothing; answering every save is allowed. An `id` that isn't a whole number (a number, or a
  decimal string), an `ok` that isn't a boolean, or an `error` that isn't a short string is
  refused with `vectorcraft:failed`. A host that never answers leaves the app as it was.
- **Unsaved changes.** `dirty` is sent when it changes (the first frame sends `false`, and in page
  mode the first frame after a graphics restart sends it again), also while the tab is hidden.
- **Once.** `ready` is sent once: if the app loses its graphics and starts again, its documents
  stay and `ready` isn't sent again (in page mode `dirty` is, as above). If it can't start again,
  it sends `failed`, whose `error` says whether the unsaved changes are kept in the browser for a
  reload to get back.
- **Refusals.** A message that is refused (an `open` that can't be read, a `configure` or `saved`
  of the wrong shape, …) is answered with `failed` whenever it comes, also before `ready`, since
  the app listens from the moment it loads. Its `error` begins with the refused message's `type`
  (`vectorcraft:open Logo.svg: …`), or `fonts:` for a `fonts` list, as the contract says, so a
  `failed` whose `error` is neither is the app failing to start, which only ever comes before `ready`.
- **Fonts.** `fonts` gives the fonts a page supplies (RFC-0034, Illustrator's Auto-activate Adobe
  Fonts), in the contract's shape and bounds: 1 to 16 font indexes in craft-font-index format, each its
  bytes (an `ArrayBuffer` or `Uint8Array` of at most 32 MiB, JSON or gzipped JSON) or an https URL with
  the index file's SHA-256. Each message gives the page's whole set, in place of the one before: a
  page adds an index by sending its set again with it, one it leaves out is gone, and the last message
  taken wins however long its fetches take. A message that is refused (the contract's bounds, or
  bytes the app couldn't copy) changes nothing: it is answered `failed`, and the set before it, if
  still waiting or being read, still applies. The `n`th index is read as the source `host:page`
  (`host:page-2`, … after the first), checked by the suite's font store, all or nothing. Their
  families are listed in the font menus at once; type set in one fetches the face of exactly its
  style from the index's URLs, with no referrer and credentials only to the page's origin, and the
  face joins only when it is the file and font its entry says. Until then, or if it fails, the type
  draws in the fallback face and Missing Fonts lists it, with Activate to retry. With `?host=parent`
  only the host gives indexes: no command, script, plug-in or agent can. In page mode
  (`data-host="page"`) any script in the page can dispatch the event, as the contract says of all
  its messages. Each message is answered with
  `vectorcraft:fontsListed` `{ families }` once the app has taken the set (the families its indexes
  list now), or with `failed` (its `error` starts `fonts:`) for a list the contract refuses, a set
  the app refused because an index couldn't be fetched or read (which the status line also says),
  or a set a later message replaced before the app read it. Unlike earlier VectorCraft builds, an
  empty list is refused, as the contract does: there is no message that takes every index away.
- **The rest of the contract.** `host` and `handoff-done` change nothing, and an
  `attach-pdf` is answered with `failed` (open a PDF with `vectorcraft:open`); one missing a
  field the contract requires (`bytes`, a whole `page` from 1, three `insertion` numbers, a
  positive `width` and `height`), or carrying a `file` (even beside `bytes`), isn't heard.

## `vectorcraft:configure`

`vectorcraft:configure` fits the app to a host that manages files itself. Every field is optional, and each message replaces the last one whole, so a field left out (or `null`) is cleared:

- `hide` lists command ids the user isn't offered, such as `file.new`, `file.open` or `file.print`. A string ending in `*` hides every id it starts (`file.openRecent*`). A hidden command leaves the menus (and `ui.menu.list`), the command palette and the buttons that run it, such as the Home button for `app.home`, and its shortcut does nothing. The host's own control requests (`window.vectorcraft.execute`) still run it. Ids are the commands' own (`engine.commands` lists them); an id no command has is ignored. At most 1,000 ids of up to 200 characters each.
- `hideMenus` lists menus to leave out of the menu bar, by their English titles (`File`, `Help`), whatever the user's language. Their commands still run by shortcut and from the command palette unless `hide` lists them too, so a host that hides `File` keeps Save on its shortcut. At most 1,000 titles of up to 200 characters each.
- `hideMark` set to `true` hides the brand mark at the left of the application bar. The Discord button at its right follows `help.discord` in `hide`, as the Home button follows `app.home`.
- `emptyMessage` is what the window says while no document is open, such as "No file open.", in place of the Home screen. It is shown as given, so the host sends it in the user's language. Up to 1,000 characters; blank means none.
- `emptyLink` is a link shown after the message, such as "Open one from the Files app"; given alone it stands in for the Home screen too. A message and link too long for one line wrap, the link below the message. VectorCraft follows nothing itself: a click sends `vectorcraft:emptyLink` to the host, which takes the user where the link says. Up to 1,000 characters; blank means none.
- `saveOnClose` set to `true` replaces the Save Changes question for a host that stores every save itself. See [Closing without the Save Changes question](#closing-without-the-save-changes-question).
- `saveRecoveredInPlace` set to `true` has Save write a copy Data Recovery restored under its own name (the name the host opened it under), as Save writes any document, a `vectorcraft:save` like any other. Without it a restored copy is saved as, the save options asking for a name with its old one suggested, since its file may have changed since it was copied: right where VectorCraft writes the file itself, but not for a host that stores every save and merges it with what changed since. Save As still asks.

A message of any other shape (`hide` or `hideMenus` not an array of non-empty strings, `hideMark`, `saveOnClose` or `saveRecoveredInPlace` not a boolean, `emptyMessage` or `emptyLink` not a string, or any of them too long) is refused with `vectorcraft:failed`, and nothing changes. Fields it doesn't name are ignored, so a newer host's configuration works on an older build, which leaves out only what it doesn't know. Send it after `ready`, and again whenever the host's needs change.

### Closing without the Save Changes question

Without `saveOnClose`, closing a modified document (File › Close, a tab's ×, Close All, Quit) asks Save / Don't Save / Cancel, and Save posts a `vectorcraft:save` that VectorCraft counts as done. A host whose store can fail would lose the edits if the document closed then. With `saveOnClose: true`:

1. Closing a modified document saves it as File › Save does: a `vectorcraft:save` with its `id`. The document stays open, and the status line says it closes once the page has stored it. (A save that asks something first, such as replacing a file that opening it lost parts of, asks as usual and closes nothing.)
2. The host stores the file and answers `vectorcraft:saved` with the save's `id`.
3. `ok` left out or `true`: the document closes, and a Close All or Quit goes on to the next modified document, saving each the same way, one at a time. If the user changed the document after the save, it stays open, still modified.
4. `ok: false`: the document stays open and counts as modified again (`dirty: true` follows); the status line shows `error`, and a Close All or Quit stops there. No answer at all leaves the document open just the same: there is no timeout.

While a close waits, other modified documents can't be closed, but documents with nothing unsaved close as usual. Closing the waiting document again, Close All or Quit saves it again and waits for that save's answer instead, so a host that never answers the first doesn't keep it open for good. If the user saves the document again meanwhile, the close waits for the answer to that newer save, since it holds more.

The host itself can still close a document and throw its changes away without any question, such as when it replaces the document with a newer copy: the command `file.close` with `discard: true` (`window.vectorcraft.execute("file.close", {index, discard: true})`, `index` defaulting to the active document) closes it unsaved with every window of it, with or without `saveOnClose`. A close waiting for the host to store it ends; a Save Changes question about it is answered as Don't Save would be, so a Close All or Quit goes on to the next modified document. While the question open is about another document, the command is refused until it is answered. No menu item or shortcut passes `discard`, so the user is never offered it. A build without this answers the command with an error (an unknown parameter), and the host can fall back to answering the Save Changes question with Don't Save (`ui.dialog.set {field: "choice", value: "dontSave"}`, then `ui.dialog.confirm`).

### Data Recovery kept by the page

On the web Data Recovery (Preferences › File Handling › Data Recovery) keeps its copies of modified documents in the browser's local storage, which holds a few megabytes per site: a large document's copy doesn't fit, and the status line says "Couldn't save recovery data". A host that stores files itself can keep the copies instead, wherever it likes (its own server, say, so they outlast the browser): load the build with `&recovery=parent` beside `host=parent` (`?host=parent&recovery=parent`), or with `?recovery=parent` for a page that runs the app with `data-host="page"`.

1. Every change to the copies is sent: `vectorcraft:recoveryWrite` creates or replaces an entry and `vectorcraft:recoveryRemove` deletes one. The host keeps each entry's bytes under its `name` exactly. A write that can't be sent fails the recovery save, which the status line reports; the host reports its own failures to store one.
2. Names are `<area>/<entry>`: each running app keeps its entries in an area of its own (`1793284512-1`), and an entry is a copy's document (`<copy>.vectorcraft`), its details (`<copy>.json`, JSON: the document's `title` and `path`, the name it was opened under, its `images` and when it was written), an image the area's copies share (`img-....blob`, named by its content, so it never changes), or the area's `heartbeat` (Unix seconds, as text, refreshed every minute while the app runs). The host may read the details, to keep each copy with the file it is of, say; the rest is VectorCraft's own.
3. A page that hosts VectorCraft later gives the entries back, after `ready`: `vectorcraft:recoveryEntries` with `entries`, each `{name, bytes}` (bytes an `ArrayBuffer` or `Uint8Array`). They join the entries held (a later message adds to them; an entry of a name already held is replaced), and VectorCraft offers the copies among them that a crash left behind, with the Recover Documents question, as the desktop app does at launch. The copies of an app that still runs (its heartbeat fresh, or its tab holding its Web Lock in this browser) are never offered, so entries from other pages and other devices may be given too. Restoring a copy moves it into this app's area, and discarding deletes it: both are sent as above.
4. VectorCraft holds the entries in memory while it runs, so a recovery save, a restore and the question answer at once without waiting for the host; the entries it holds are only those it wrote and was given.

At most 100,000 entries per message, each name up to 300 characters with a single `/` between non-blank parts. A message of any other shape, or one sent without `recovery=parent`, is refused with `vectorcraft:failed`, and none of it is taken. Without `recovery=parent` nothing changes: the copies stay in local storage and the recovery messages are never sent.

### Task bar actions (host-only)

These messages are for one host page and are not offered to other embedders: they let the page put
its own buttons on the Contextual Task Bar, the floating bar under the selection, for actions the
page runs itself.

**`vectorcraft:taskBar`** gives the page's actions, `{ actions: [{ id, label, icon?, when, linked?, enabled? }] }`, at most 16. Each message replaces the last list whole; an empty array clears it.

- `id` (1 to 100 characters) is the page's name for the action, unique in the list.
- `label` (1 to 60 characters) is what the button says, already in the user's language.
- `icon` (optional, up to 64 characters) names one of VectorCraft's icons; a name it doesn't have draws the label alone.
- `when` is `image` (one image selected, with the Selection, Direct Selection or Group Selection tool) or `clipGroup` (one clip group selected). Never with the Artboard tool.
- `linked` (optional, default `false`) shows the action only for a linked picture: the image itself, or the one image a clip group holds directly.
- `enabled` (optional, default `true`): a disabled action is drawn dimmed and doesn't click. Send the list again to turn it on.
- `panel` (optional): the id of a host panel anchored to the task bar (below). The action opens and closes that panel as a popover under the bar, the way Shape Properties opens, in place of posting `vectorcraft:taskBarAction`.

The actions come after the bar's own, before the Fill and Stroke chips. They are not commands, so
`hide` doesn't touch them. A page that hides `window.taskBar` keeps the user from hiding the bar and
its actions with it: More Options' Hide Bar still shows (the framework's own row) but does nothing. A message of
any other shape is refused with `vectorcraft:failed`, and nothing changes; fields it doesn't name are
ignored.

**`vectorcraft:taskBarAction`** tells the host an action was clicked: `{ id, selection }`, the
objects selected when it was, by the ids `document.inspect` and `select.set` use. VectorCraft runs
nothing itself.

**`vectorcraft:selection`** tells the host whenever the selected objects change, `{ ids }`: the
active document's, `[]` while none is open, the first one after the first frame. Selecting a path's
anchors alone doesn't change it.

### Host panels (host-only)

**`vectorcraft:panel`** fills a panel with the host page's items, `{ id, title, anchor, content }`, drawn with VectorCraft's own widgets. Sending a panel again with the same `id` replaces its items; `{ id, close: true }` takes it away.

- `anchor: "taskBar"`: a popover under the Contextual Task Bar, opened and closed by the task bar action whose `panel` names it. It closes with Escape or a click outside it.
- `anchor: "dock"`: a panel of the docking system, `host:<id>`, which floats, tabs, docks and closes like any other. `window.panel {panel: "host:<id>"}` shows it; it floats the first time. A docked panel sent again keeps its place.

`content` is at most 64 items, top to bottom:

- `{kind: "text", text, tone?}`: up to 2,000 characters; `tone` is `hint` (dimmed) or `error`.
- `{kind: "button", id, label, primary?, enabled?, icon?}`. `icon` names one of the app's icons (`trash-2`, say), drawn in place of the label, which is then its tooltip and its name to a screen reader; an icon the app doesn't have shows the label.
- `{kind: "row", items: [buttons]}`: buttons side by side.
- `{kind: "textArea", id, label, value, placeholder?, maxChars?}`: VectorCraft keeps the text being typed. While the field has the keyboard, a `value` sent again is ignored, so the page can resend the panel without undoing the typing. `maxChars` (1 to 4,000) is held while typing.
- `{kind: "checkbox", id, label, checked, enabled?}`.
- `{kind: "separator"}`.
- `{kind: "list", items: [{id, text, tone?, buttons?}]}`: at most 200 rows; a row's buttons are named `<row id>/<button id>` in events.

Ids are 1 to 100 characters and unique in the panel (a row's buttons within the row); labels and titles at most 100 characters. A page fills at most 8 panels. A message of any other shape is refused with `vectorcraft:failed`, and nothing changes; fields it doesn't name are ignored.

**`vectorcraft:panelEvent`** tells the page what the user did: `{ panel, id, kind: "click", selection }` for a button (never a disabled one), with the objects selected then; `{ panel, id, kind: "change", value }` for a checkbox (its new boolean) or a text area (its text, each frame it changes and once more as it loses the keyboard).

### A host region on an image (host-only)

**`vectorcraft:region`** marks a box on one image of the active document: `{ image, rect: { left, top, right, bottom }, overlay?, editable? }`. `image` is the image's id (as `document.inspect` and `select.set` use), `rect` is in the image's own relative units (0 to 1 from its top-left corner), `overlay` is a PNG (at most 8 MB and 4,096 pixels a side) laid over the whole image with its own alpha, and `editable` (default `false`) lets the user move and resize the box. There is one region at a time: a new message replaces it, and `{ clear: true }` takes it away. A region or masks message is applied once a frame, so one a later message supersedes before then gets no answer. An `image` that isn't an image of the active document is refused with `vectorcraft:failed`.

Both are drawn through the image's own placement, over the art and under the selection's handles, so they follow the image moved, scaled or rotated and the view zoomed, turned or scrolled. When the image is in a clip group whose clip path is a rectangle square to the screen, they are clipped to it. They are drawn only while the document they were marked in is active and the image is there.

While the image (or the clip group holding it) is selected with the Selection or Direct Selection tool, an editable box's inside drags it and its corners resize it, before the tool sees the pointer; it stays inside the image and at least 5% of it on each side. Letting go posts **`vectorcraft:regionChanged`** `{ image, rect }` once; Escape during a drag puts the box back and posts nothing. None of it is the document's: no undo step, nothing saved, the document not marked changed.

**`vectorcraft:masks`** `{ image }` shows that image's opacity mask as two tints over it, drawn from the mask as it is now: the mask's white art red and its other art green, the rest clear. When the image is in a clip group, the tints cover the whole frame, the region the group clips to as the canvas clips it (its clip path's live effects reshape it; that path's own opacity or visibility changes nothing), and the part the picture as drawn (a distortion included) leaves empty is green whatever the mask has there. A hidden picture, or one in a hidden group or layer, has none. The tints are made again when the document changes; during a drag or a stroke the last ones stay, except that they are hidden while it moves the picture within its frame or reshapes the frame, until it ends. A host page uses it for a mask that doesn't clip, whose white and black art are two masks of its own: what to keep, and what to generate, which is always wherever the frame has no picture. There is one at a time; `{ clear: true }` takes it away; an `image` that isn't an image of the active document is refused. Nothing is the document's.

### Badges on artboards (host-only)

**`vectorcraft:artboardBadges`** `{ uid?, badges: [{ artboard, icon?, tooltip }] }` puts a small icon in the top right corner of each artboard it names, whose tooltip says what the host page has under way there. `artboard` is the artboard's id, each named once, `icon` is one of the app's icons by name (a plain one when it is left out or the app has no such icon), and `tooltip` is a string of 1 to 500 characters, already in the user's language. A message holds the whole set, at most 1,000: it replaces the last one, and `[]` takes every badge away. Like a region, it is applied once a frame.

Artboard ids are each document's own, so badges belong to one document: the one whose `uid` the message gives (as `document.inspect` reports it, a whole number), or without one the document active when the message is applied. A host that reads the document before it sends should name it, since another may be in front by then. The badges aren't drawn while another document is active, they come back with theirs, and they are gone once it closes (a document opened again is a new one, with a new `uid`: the host sends them again). A message with badges and a `uid` no open document has, or with none and no document open, is refused with `vectorcraft:failed`; one naming an artboard the document hasn't got is taken, and that badge isn't drawn. A badge takes no click or drag from the tool under it, and is left out of Presentation Mode. Nothing is the document's.

## An example host

```html
<iframe id="editor" src="/vectorcraft/index.html?host=parent"></iframe>
<script>
  const editor = document.getElementById("editor");
  window.addEventListener("message", async (event) => {
    if (event.source !== editor.contentWindow || event.origin !== location.origin) return;
    const message = event.data;
    switch (message.type) {
      case "vectorcraft:ready": {
        const bytes = await (await fetch("/files/logo.svg")).arrayBuffer();
        editor.contentWindow.postMessage({ type: "vectorcraft:configure", hide: ["file.new", "file.open", "file.openRecent*", "app.home"], emptyMessage: "No file open.", emptyLink: "Open one from the Files app", saveOnClose: true }, location.origin);
        editor.contentWindow.postMessage({ type: "vectorcraft:open", name: "logo.svg", bytes }, location.origin, [bytes]);
        break;
      }
      case "vectorcraft:save": {
        const stored = await fetch(`/files/${encodeURIComponent(message.name)}`, { method: "PUT", body: message.bytes });
        // Needed only with saveOnClose: a close waits for this.
        editor.contentWindow.postMessage({ type: "vectorcraft:saved", id: message.id, ok: stored.ok, error: stored.ok ? undefined : `Not saved: the server said ${stored.status}` }, location.origin);
        break;
      }
      case "vectorcraft:emptyLink":
        location.assign("/files");
        break;
      case "vectorcraft:dirty":
        document.title = message.dirty ? "• Logo" : "Logo";
        break;
      case "vectorcraft:failed":
        console.error(message.error);
        break;
    }
  });
</script>
