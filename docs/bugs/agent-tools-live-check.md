# Agent tools: what is left to check and do

All 21 MCP tools were tested on 2026-12-17 against a Windows 11 machine (German UI, input language English (US),
Microsoft Defender on). The fixes below were made afterwards without a connection. `cargo test` covers them against
IronRDP's server, which never turns down clipboard text, has no autocompletion and no antivirus, so they still need a
check on Windows. Nothing is released yet.

## Results

| Tool                                                                        | Result on Windows                                                                                                                          | Now                            |
| --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------ |
| `screenshot`, `zoom`, `status`, `wait`, `cursor_position`, `mouse_move`     | Work                                                                                                                                       |                                |
| `left_click`, `double_click`, `triple_click`, `right_click`, `middle_click` | Work: Windows received exactly the button events sent, double click included                                                               |                                |
| `left_click_drag`, `left_mouse_down`, `left_mouse_up`                       | Work                                                                                                                                       |                                |
| `scroll`                                                                    | Works in all four directions, 120 units per notch                                                                                          |                                |
| `key`, `hold_key`                                                           | Work; `hold_key` presses once, without key repeat                                                                                          |                                |
| `type`                                                                      | Text longer than about 30 characters came out garbled in consoles and the Run dialog: characters lost, repeated or reordered, extra Enters | Fixed, check on Windows        |
| `clipboard_write`                                                           | Windows sometimes turned the text down; the tool still answered OK and the old content stayed                                              | Fixed, check on Windows        |
| `clipboard_read`                                                            | Right after `ctrl+c` it returned the previous text                                                                                         | Fixed, check on Windows        |
| `run_powershell`                                                            | Never returned a result                                                                                                                    | Partly fixed; needs a decision |

## Fixed in code

- `type` sends one keystroke per packet with 20 ms between them, about 50 characters a second, instead of 64
  characters at once. `key` with `repeat` pauses the same way. The tool description suggests `clipboard_write` and
  `ctrl+v` for long text.
- `clipboard_write` waits until Windows accepts the text and offers it up to four more times when Windows turns it
  down. Then it reports an error, and `clipboard_read` returns what the remote still holds.
- `clipboard_read` waits up to 1 s after the last action for a copy on the remote computer to arrive.
- `run_powershell` types its command with the paced typing. Nothing it sends names the app any more: the markers are
  `#run:` and `RUN:`.

## Check on Windows

Run the build of this commit (`cargo run --release`), connect, and use only harmless windows such as Notepad or a
PowerShell console you opened. Compare text by copying it back (`ctrl+a`, `ctrl+c`, `clipboard_read`), not from
screenshots: once, PowerShell's error message did not fit the line shown on screen.

1. **`type`**: type a line of about 150 characters with symbols and umlauts into Notepad, into a PowerShell console in
   Windows Terminal, and into the Run dialog while its history has an entry that starts the same way. Copy each back
   and compare. If it is still garbled, raise `KEYSTROKE_GAP` in `src/agent.rs`; if it is exact everywhere, try a
   lower value.
2. **`clipboard_write`**: write about 20 different texts in a row and check each with `Get-Clipboard` in a console.
   Every call must either put the text there or return an error. `journalctl --user | grep "rejected our format list"`
   shows when Windows turned one down.
3. **`clipboard_read`**: select text, `key ctrl+c`, then `clipboard_read` at once. It must return the new text.
4. **Modifier clicks**: `left_click` with `ctrl+shift` delivered Shift only after the click, and Windows switched the
   input language afterwards. Ctrl+Shift is Windows' shortcut for switching the keyboard layout, which probably
   explains both. Check `shift` and `ctrl` clicks on their own, and `ctrl+shift` with that shortcut turned off. If
   Shift still arrives late, look at `press_modifiers` in `src/agent.rs`.
5. **Keyboard layout**: `status` reported the connection's layout as German (0x0C07) while Windows used English (US).
   `key` maps letters to keys of the connection's layout, so `ctrl+z` presses the key that is Y on a US layout. Check
   `key ctrl+z` in Notepad with each input language active. If it fails, setting the connection's layout to the one
   Windows uses should fix it; otherwise `status` should warn about the mismatch.
6. **`right_click` on the desktop**: the first right-click after connecting showed no menu; after a left-click it
   worked. Try it right after connecting.

## Decide

### `run_powershell` and Microsoft Defender

The Run dialog started PowerShell with the command that runs the clipboard (it appeared in the Run history), but
PowerShell was gone at once, even with `-NoExit`. Plain `powershell` from the Run dialog stayed open. A hidden PowerShell
started from the Run dialog that runs the clipboard is the "ClickFix" malware pattern, and Microsoft Defender looks for
it. On managed machines, each call may then raise a security alert for the administrators.

1. Confirm it on the test machine, read-only: Windows Security → Virus & threat protection → Protection history, or
   `Get-MpThreatDetection` in a PowerShell console.
2. If Defender stops it, choose one:
   - Remove `run_powershell`. Agents can open a console with the other tools and read the output from the screen or
     the clipboard.
   - Rebuild it around a visible PowerShell console that the agent opens and pastes into, so the user sees what runs.
   - Keep it for machines without such protection, and say so in the tool description.

   Until then, the MCP server instructions in `src/mcp.rs` still recommend `run_powershell` for exact information.
3. If Defender is not the cause, check whether the command now arrives intact in the Run dialog. If its autocompletion
   still garbles it, paste the command instead of typing it: write the command, wait for Windows to accept it, press
   `ctrl+v`, write the script, then press Enter, with a command that waits until the script is on the clipboard. The
   Run dialog joins pasted lines into one, so the command and the script cannot travel in one text.

### Smaller questions

- `hold_key` presses a key once, while a held key on a real keyboard repeats. Decide whether it should send repeats.
- The app's name still reaches the remote computer in two places: as the client name when the local hostname is
  unknown (`client_name` in `src/session.rs`), and as the shared folder `\\tsclient\rdpilot` when that is turned on
  (`src/drive.rs`).

## Clean up the test machine

- The Run history holds the test commands and garbled launch commands, some with the app's name. Clear it under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU`, or leave it.
- Check the input language in the taskbar, and switch it back with Win+Space if needed.

## Release

When the checks pass, release 0.3.2 as described in `AGENTS.md`.
