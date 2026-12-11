# Changelog

## 0.3.1

- Fixed: from the second capture on, toolbar clicks could run more than once: the compact toolbar's arrow opened and closed again, and Save, Copy or Pin could act twice. Each capture's toolbar now drops its handlers when it goes

## 0.3.0

New switches in Settings > Editor:

- Draw outside the selection (off by default): arrows, pen, shapes and text work anywhere on the frozen, dimmed screen, handy for pointing at things during a screen share. Copy and save still take only the selection; redaction stays inside it
- Hints (on by default): turn off to hide the prompts and notices at the bottom of the screen. Errors still show
- Compact toolbar (off by default): every capture opens with only text, pin, save, copy and cancel; the arrow next to the grip shows the rest for that capture

Also: double click copies only when it lands inside the selection.

## 0.2.2

- Fixed: changing a mode shortcut in Settings did nothing. Windows does not pass keys to the global keyboard hook while the app's own window is in front, so Settings now reads the keys itself
- Capture shortcuts also work while Settings or a pinned shot is in front
- The keyboard hook is re-installed every few seconds in case Windows drops it
- Keys from on-screen keyboards, remote desktop and macro tools are recognised when recording a shortcut
- Pin: Ctrl+C works with any keyboard layout
- Settings: shortcut labels line up with their descriptions
- Tray > Copy diagnostics includes the keyboard hook state

## 0.2.1

- Capture mode shortcuts can be changed in Settings: click one, press new keys. Backspace turns a mode off
- Alt and Win shortcuts no longer leave the window menu or Start menu open on release

## 0.2.0

- Capture modes: Shift+PrintScreen copies a region on release, Alt+PrintScreen copies the active window, Ctrl+Shift+PrintScreen copies the text in a region
- Copy text from the editor (Ctrl+Shift+C), using the OCR built into Windows
- Optional "Work over admin windows": runs elevated so PrintScreen works over Task Manager and other admin apps
- Fixed: on several monitors the first capture after idle could squeeze every screen into one
- Fixed: Undo/Redo stayed disabled after drawing until another tool was clicked
- Fixed: editor shortcuts did nothing with a non-Latin keyboard layout active
- Fixed: holding PrintScreen started several captures
- Ctrl+S saves straight to the folder; Ctrl+Shift+S still asks where
- Tray > Copy diagnostics: sizes and timings of recent captures, for bug reports
- Copy text reads mixed Russian/English correctly (two OCR passes merged word by word)
- Settings redesigned: capture modes up front, plain rows, changes save instantly
- Russian interface; follows the Windows language by default, switchable in Settings
- Toolbar sits under the selection (above it near the screen edge, inside only when neither fits) and stays on that monitor

## 0.1.0

First release.
