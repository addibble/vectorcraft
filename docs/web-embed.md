# Hosting VectorCraft's web build in a page

## Document fonts beside the web build

Serve an optional `fonts/manifest.txt` beside the web app. Each line lists a font in
craft-fonts manifest format, or its short form `family | style | fonts/file.ttf`.
For example:

```text
My Family | Regular | fonts/MyFamily-Regular.ttf
My Family | Bold | fonts/MyFamily-Bold.otf
```

The full manifest can include the SHA-256 field to verify the file. Paths are relative
to the app and stay inside its `fonts/` directory. TTF, OTF, TTC and OTC files are
supported. Font collections need only one download even when several faces are listed.

The fonts load in the background after the app starts and become available in its
document font menus and existing text as they arrive. The optional manifest is limited
to 256 KiB and 256 distinct files, with a 64 MiB per-file limit and a 256 MiB total
download budget per app session. A failed file is skipped. Automatic web fonts and manifest fonts
have their own loading path, separate from the session upload budget for the file picker and page API.

A page can run VectorCraft's web build and act as its file system: it opens files in the app, and
it stores what the app saves and exports, which would otherwise be browser downloads. The
messages are the contract every Craft app's web build speaks, from
[`craft-web-host`](https://github.com/storytold/craft-libs/tree/main/crates/web-host)
(storytold/craft-libs#358), with the `vectorcraft:` prefix. VectorCraft's side is
`apps/vectorcraft-web/src/host.rs`.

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

With `&recovery=none` as well (`?host=parent&recovery=none`, or `?recovery=none` with `data-host="page"`), Data Recovery
keeps no copies and offers none when the app starts: for a host that stores every change itself. Work that the host has
not stored is then lost if the page crashes. The parameter does nothing for an app that isn't hosted.

VectorCraft adds a few messages of its own to the contract's (`vectorcraft:configure`, `vectorcraft:emptyLink`) and some
optional fields. A host that sends none of them gets the contract's behavior.

## Messages

| Type | Direction | Fields | Meaning |
|---|---|---|---|
| `vectorcraft:ready` | app → host | `version`, `appVersion`, `file: false` | the app runs: send a file now |
| `vectorcraft:host` | host → app | `confirmsSaves` | the host answers every save with `saved` or `save-failed` |
| `vectorcraft:open` | host → app | `name`, `bytes`, `title?` | open this file; its tab shows `title` |
| `vectorcraft:fonts` | host → app | `indexes` | the font indexes of the fonts the page supplies |
| `vectorcraft:save` | app → host | `name`, `bytes`, `id`, `saveAs: false` | a file the app would download: store it |
| `vectorcraft:saved` | host → app | `id` | the save `id` is stored |
| `vectorcraft:save-failed` | host → app | `id`, `error` | the save `id` could not be stored, and why |
| `vectorcraft:dirty` | app → host | `dirty` | whether any open document has unsaved changes |
| `vectorcraft:failed` | app → host | `error` | the app couldn't start or gave up on its graphics, or a message from the host was refused |
| `vectorcraft:configure` | host → app | `hide`, `hideMenus`, `hideMark`, `emptyMessage`, `emptyLink`, `saveOnClose` | fit the app to a host that manages files itself |
| `vectorcraft:emptyLink` | app → host | none | the user clicked the empty window's link |
| `vectorcraft:taskBar` | host → app | `actions` (array of `{id, label, icon?, when, linked?, enabled?, panel?}`) | the host page's own buttons on the Contextual Task Bar, for the selections `when` names |
| `vectorcraft:taskBarAction` | app → host | `id`, `selection` (array of numbers) | the user clicked action `id`, with these objects selected |
| `vectorcraft:selection` | app → host | `ids` (array of numbers) | the selected objects changed (the active document's; none with no document open) |
| `vectorcraft:panel` | host → app | `id`, `title`, `anchor` (`taskBar` or `dock`), `content` (array of items); or `id` and `close: true` | a panel the host page fills, drawn with VectorCraft's widgets |
| `vectorcraft:panelEvent` | app → host | `panel`, `id`, `kind` (`click` or `change`), `selection` (array of numbers, a click) or `value` (a change) | the user clicked a button or changed a field of a host panel |
| `vectorcraft:masks` | host → app | `image`; or `clear: true` | the image's opacity mask shown as two tints over it, its white art red and the rest green, with the part of its frame it leaves empty |
| `vectorcraft:artboardBadges` | host → app | `uid` (optional), `badges` (array of `{artboard, icon?, tooltip}`) | a small icon on each artboard named, its tooltip on hover |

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
  The document keeps `name`, which saves, exports, Document Info and the questions about the file
  go by. Once the document's name changes (Save As), its tab shows the new name. A file that asks
  for import options before it opens (a PDF with several pages or a password, a drawing, a text
  file or a layered PSD) shows its name. A `title` that
  isn't such a string is refused with `vectorcraft:failed`, and the file doesn't open.
  `window.vectorcraft.openFile(name, bytes, {title})` takes one too.
- **Saving.** Every file the app would otherwise download comes as `vectorcraft:save`: Save,
  Save As, Save a Copy and exports alike, each under its own name (`logo.vectorcraft`,
  `logo.png`), with `saveAs: false`; the host tells them apart by name. `id` numbers the saves
  since the app started, as a decimal string (`"1"`, `"2"`, …). A save is done once it is posted,
  so the document counts as saved even if the host later fails to store it, unless the host
  confirms its saves (below). With `?host=parent` the bytes come as a transferred
  `ArrayBuffer`. A page script that turns on `window.vectorcraft.captureDownloads(true)` takes
  the files first; those aren't posted.

  Pending as of 2026-12-22 UTC, PR #12630 proposes distinguishing a primary document's accepted Save As
  or first adopted filename from ordinary saves, copies, exports and companion files. Hosts should
  continue to use the current `saveAs: false` contract until that change lands.
- **Confirming saves.** A host that sends `vectorcraft:host` with `confirmsSaves: true` answers every
  `vectorcraft:save` with `vectorcraft:saved {id}` once the file is stored, or with
  `vectorcraft:save-failed {id, error}`, whose `error` (up to 1,000 characters, in the user's
  language) the user is shown. Until then the document stays unsaved, and closing it, Close All and
  Quit wait for the answer. After `save-failed` the document stays open and unsaved. Either answer to a
  document's save settles its earlier ones too, so answers may come in any order. A save the host
  never answers leaves the document unsaved: there is no timeout. Exports and copies carry an `id`
  as well, and nothing waits for their answers: the user is told of a `save-failed` for one, with its
  name and the `error`. A later `host` without `confirmsSaves` turns this off,
  and the saves still waiting count as stored. Answers received before that message stand.
  A newer save stored immediately also settles earlier saves of that document.
  Turning confirmations back on applies only to new saves, even within the same frame.
- **Unsaved changes.** `dirty` is sent when it changes (the first frame sends `false`, and in page
  mode the first frame after a graphics restart sends it again), also while the tab is hidden.
- **Once.** `ready` is sent once: if the app loses its graphics and starts again, its documents
  stay and `ready` isn't sent again (in page mode `dirty` is, as above). If it can't start again,
  it sends `failed`, whose `error` says whether the unsaved changes are kept in the browser for a
  reload to get back.
- **Fonts.** `fonts` gives the fonts a page supplies (RFC-0034), in the contract's shape and
  bounds: 1 to 16 font indexes in craft-font-index format, each its bytes or an https URL with the
  index file's SHA-256. Each message gives the page's whole set in place of the one before, and the
  last message sent wins however long its fetches take (a set replaced before it is read isn't
  answered): a page adds an index by sending its set
  again with it. A set is read all or nothing. One that is refused, or whose index can't be
  fetched or read, still supersedes pending sets, keeps the installed catalog and is answered with `vectorcraft:failed`, its `error` starting
  `fonts:`. The indexes' families are listed in the font menus at once, and browsing families or styles fetches
  nothing. Type set in one fetches the face of exactly its style from the index's URLs, with no
  referrer and credentials only to the page's origin, and the face joins only when it is the file
  and font its entry says. Until then, or if it fails, the type draws in the fallback face; Missing
  Fonts lists a face that failed, with Activate to ask for it again. Only the page gives indexes:
  no command, script, plug-in or agent can. Fonts the page has as files can use the page API below.
- **The rest of the contract.** `handoff-done` changes nothing, and an
  `attach-pdf` is answered with `failed` (open a PDF with `vectorcraft:open`); one missing a
  field the contract requires (`bytes`, a whole `page` from 1, three `insertion` numbers, a
  positive `width` and `height`), or carrying a `file` (even beside `bytes`), isn't heard.

## Fitting the app to its host

`vectorcraft:configure` fits the app to a host that manages files itself. Every field is optional, and each message
replaces the last one whole, so a field left out (or `null`) is cleared:

- `hide` lists command ids the user isn't offered, such as `file.open` or `file.print`. Hide `file.newDialog` for File ›
  New and the Home screen's new documents; `file.new` makes the document of a Home screen preset. A string ending in
  `*` hides every id it starts (`file.reopenClosed*`), and `panel:` with a panel's id hides that panel's rows
  (`panel:fonts`).
  Hidden commands leave the menu bar, command palette, canvas and tab context menus, panel menus, touch actions,
  task bar, custom command buttons and Quick Actions (including More). This includes results for individual panels,
  effects and settings. Their command shortcuts do nothing. The Home screen and title bar, the Tools panel's Search
  and Edit Toolbar buttons, Open Drawing in Create Font, and document, selection and image actions in the Control
  bar follow the same setting. A custom toolbar or Quick Actions arrangement keeps a hidden button's place.
  Hiding a panel's command leaves any open panel in place.

  The setting controls command offers. Users can still edit with tools, gestures, field shortcuts and the controls
  inside panels and dialogs, including their own lists, options and editing buttons. For example, hiding
  `artboard.rearrange` removes the menu and Quick Actions entries, and the Artboards list still has its own control.
  File drops, commands within other operations, scripts and the host's own requests (`window.vectorcraft.execute`)
  still work. `engine.commands` lists the ids. Unknown names are ignored. At most 1,000 ids of up to 200 characters.
- `hideMenus` lists menus to leave out of the menu bar, by their English titles (`File`, `Help`). Their commands still
  run by shortcut and from the command palette unless `hide` lists them too. At most 1,000 titles of up to 200
  characters.
- `hideMark` set to `true` hides the brand mark in the title bar. The Discord button follows `help.discord` in `hide`.
- `emptyMessage` is what the window says while no document is open, such as "No file open.", in place of the Home screen,
  in the user's language. Up to 1,000 characters.
- `emptyLink` is a link shown after the message, such as "Open one from the Files app". VectorCraft follows nothing
  itself: a click sends `vectorcraft:emptyLink`. Up to 1,000 characters.
- `saveOnClose` set to `true` saves a modified document when it is closed, in place of asking Save Changes. Close All
  and Quit save each one in turn. With `confirmsSaves` each document closes once its save is stored, and is saved again
  first if it was edited meanwhile. A save that fails leaves the document open and ends the Close All or Quit. A save that
  asks something first, such as a name and a format, still asks.

A message of any other shape is refused with `vectorcraft:failed`, and nothing changes. Fields it doesn't name are
ignored. Send it after `ready`, and again whenever the host's needs change.

The host can close a document and throw its changes away without a question, such as when it replaces the document with a
newer copy: `window.vectorcraft.execute("file.close", {index, discard: true})`, `index` defaulting to the active document.
A question open about that document ends, and a Close All or Quit goes on.

## The page's own buttons and marks

These messages let the page put
its own buttons on the Contextual Task Bar, the floating bar under the selection, for actions the
page runs itself.

**`vectorcraft:taskBar`** gives the page's actions, `{ actions: [{ id, label, icon?, when, linked?, enabled? }] }`, at most 16. Each message replaces the last list whole; an empty array clears it.

- `id` (1 to 100 characters) is the page's name for the action, unique in the list.
- `label` (1 to 60 characters) is what the button says, already in the user's language.
- `icon` (optional, up to 64 characters) names one of VectorCraft's icons; a name it doesn't have draws the label alone.
- `when` is `image` (one image selected, with the Selection, Direct Selection or Group Selection tool) or `clipGroup` (one clip group selected). Never with the Artboard tool.
- `linked` (optional, default `false`) shows the action only for a linked picture: the image itself, or the one image a clip group holds directly.
- `panel` (optional): the id of a host panel anchored to the task bar (below). The action opens and closes that panel as a popover under the bar, the way Shape Properties opens, in place of posting `vectorcraft:taskBarAction`.
- `enabled` (optional, default `true`): a disabled action is drawn dimmed and doesn't click. Send the list again to turn it on.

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

### Host panels

**`vectorcraft:panel`** fills a panel with the host page's items, `{ id, title, anchor, content }`, drawn with VectorCraft's own widgets. Sending a panel again with the same `id` replaces its items; `{ id, close: true }` takes it away.

- `anchor: "taskBar"`: a popover under the Contextual Task Bar, opened and closed by the task bar action whose `panel` names it. It closes with Escape or a click outside it.
- `anchor: "dock"`: a panel of the docking system, `host:<id>`, which floats, tabs, docks and closes like any other. `window.panel {panel: "host:<id>"}` shows it; it floats the first time. A docked panel sent again keeps its place.

`content` is at most 64 items, top to bottom:

- `{kind: "text", text, tone?}`: up to 2,000 characters; `tone` is `hint` (dimmed) or `error`.
- `{kind: "button", id, label, primary?, enabled?, icon?}`. `icon` names one of the app's icons (`trash-2`, say), drawn in place of the label, which is then its tooltip and its name to a screen reader; an icon the app doesn't have shows the label.
- `{kind: "row", items: [buttons]}` shows buttons side by side. The `items` array is required. A button in a row or list can omit `kind` or set it to `"button"`.
- `{kind: "textArea", id, label, value, placeholder?, maxChars?}`: VectorCraft keeps the text being typed. While the field has the keyboard, a `value` sent again is ignored, so the page can resend the panel without undoing the typing. `maxChars` (1 to 4,000, by default 4,000) is held while typing.
- `{kind: "checkbox", id, label, checked, enabled?}`.
- `{kind: "separator"}`.
- `{kind: "list", items: [{id, text, tone?, buttons?}]}`: at most 200 rows; a row's buttons are named `<row id>/<button id>` in events.

Ids are 1 to 100 characters and unique in the panel (a row's buttons within the row). Each click must have a unique event ID, including the combined `<row id>/<button id>` of a list button. Labels and titles are at most 100 characters. A page fills at most 8 panels. A message of any other shape is refused with `vectorcraft:failed`, and nothing changes; fields it doesn't name are ignored.

**`vectorcraft:panelEvent`** tells the page what the user did: `{ panel, id, kind: "click", selection }` for a button (never a disabled one), with the objects selected then; `{ panel, id, kind: "change", value }` for a checkbox (its new boolean) or a text area (its text, each frame it changes and once more as it loses the keyboard).

### An image's mask as tints

**`vectorcraft:masks`** `{ image }` shows that image's opacity mask as two tints over it, drawn from the mask as it is now: the mask's white art red and its other art green, the rest clear. When the image is in a clip group, the tints cover the whole frame, the region the group clips to as the canvas clips it (its clip path's live effects reshape it; that path's own opacity or visibility changes nothing), and the part the picture as drawn (a distortion included) leaves empty is green whatever the mask has there. A hidden picture, or one in a hidden group or layer, has none. The tints are made again when the document changes; during a drag or a stroke the last ones stay, except that they are hidden while it moves the picture within its frame or reshapes the frame, until it ends. A host page uses it for a mask that doesn't clip, whose white and black art are two masks of its own: what to keep, and what to generate, which is always wherever the frame has no picture. There is one at a time; `{ clear: true }` takes it away; an `image` that isn't an image of the active document is refused. Nothing is the document's.

### Badges on artboards

**`vectorcraft:artboardBadges`** `{ uid?, badges: [{ artboard, icon?, tooltip }] }` puts a small icon in the top right corner of each artboard it names, whose tooltip says what the host page has under way there. `artboard` is the artboard's id, each named once, `icon` is one of the app's icons by name (a plain one when it is left out or the app has no such icon), and `tooltip` is a string of 1 to 500 characters, already in the user's language. A message holds the whole set, at most 1,000: it replaces the last one, and `[]` takes every badge away. It is applied once a frame, so one a later message supersedes before then gets no answer.

Artboard ids are each document's own, so badges belong to one document: the one whose `uid` the message gives (as `document.inspect` reports it, a whole number), or without one the document active when the message is applied. A host that reads the document before it sends should name it, since another may be in front by then. The badges aren't drawn while another document is active, they come back with theirs, and they are gone once it closes (a document opened again is a new one, with a new `uid`: the host sends them again). A message with badges and a `uid` no open document has, or with none and no document open, is refused with `vectorcraft:failed`; one naming an artboard the document hasn't got is taken, and that badge isn't drawn. A badge takes no click or drag from the tool under it, and is left out of Presentation Mode. Nothing is the document's.

## Add document fonts for this session

The Type menu's Add Font Files command opens the browser's file picker for
TTF, OTF, TTC and OTC files. The chosen fonts become available to document text
and font menus until the page reloads.

A script running in the app's page can also register bytes it already has:

```js
const result = vectorcraft.addFont("MyFamily-Regular.ttf", fontBytes);
console.log(result.added);
```

`fontBytes` is a Uint8Array. The method returns an object with an `added`
field containing the number of new faces. It throws an Error for an invalid
file, a duplicate, or a file over the byte limit.
Each font file is limited to 64 MiB, and fonts added through the picker and this
method share a 256 MiB session budget. The catalog holds up to 1,000 added face
records. A collection with new faces uses one record for each readable face in
the file.
The picker rejects the entire selection before reading if a file exceeds the
per-file limit or the session budget remaining when the picker opened. The app
checks the live budget as it adds each file and skips individual files that
exceed it.
The app does not install these fonts into the
operating system.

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
        editor.contentWindow.postMessage({ type: "vectorcraft:host", confirmsSaves: true }, location.origin);
        editor.contentWindow.postMessage({ type: "vectorcraft:open", name: "logo.svg", bytes }, location.origin, [bytes]);
        break;
      }
      case "vectorcraft:save": {
        const stored = await fetch(`/files/${encodeURIComponent(message.name)}`, { method: "PUT", body: message.bytes });
        const answer = stored.ok ? { type: "vectorcraft:saved" } : { type: "vectorcraft:save-failed", error: `The server said ${stored.status}` };
        editor.contentWindow.postMessage({ ...answer, id: message.id }, location.origin);
        break;
      }
      case "vectorcraft:dirty":
        document.title = message.dirty ? "• Logo" : "Logo";
        break;
      case "vectorcraft:failed":
        console.error(message.error);
        break;
    }
  });
</script>
