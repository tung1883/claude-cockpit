# Persistence test (throwaway)

Question: can a pane's program keep running after its window is closed, and can
a new window reconnect to it? This decides whether umbr can have a tmux-like
server. It is not part of umbr and shares no code with it.

## Run it in your own terminal

Build once, from this folder:

```powershell
.\build.ps1
```

1. `.\target\release\ptest.exe start` and wait for the count to move. Note the
   `process` and `run` values.
2. Type a few letters.
3. Close the whole window with the X button.
4. Wait about 30 seconds.
5. In a new window: `.\target\release\ptest.exe attach`.
6. Resize the window, then type again.
7. `Ctrl+Q` leaves the viewer. `.\target\release\ptest.exe stop` ends everything.

| You see | Meaning |
|---|---|
| Same `process` and `run`, count about 30 higher | Pass |
| Count starts again, or `process` / `run` changed | Fail: a new program |
| "nothing to reconnect to" | Fail: the server stopped or is unreachable |
| Same values but a broken picture | The program survived; redraw needs work |

`ptest status` shows whether the server is alive without attaching, and whether
it could leave the job of the process that started it. `ptest start <program>`
runs something else instead of the counter.

## Results so far (27 Nov 2026, Windows 10)

Run with the console host window (`conhost.exe`), not necessarily the terminal
app you use daily:

| Check | Result |
|---|---|
| Control: counter run directly, window closed | Process gone |
| Through the server, window closed, 30 s wait | Same process and run id; count went 6 to 36 |
| Reconnect from a virtual terminal at another size (120x30 to 90x20) | Redrawn at the new size, same process |
| Typing after reconnecting | Arrived |
| `stop` | No `ptest` processes left |

In the first real-window run the counter showed one typed `u` that the script did
not send. Three later fresh starts with no typing showed nothing, so it was most
likely a real keypress while that window had focus; not proven.

**Not covered:** your own terminal app, Claude or Codex in the pane, several
panes or viewers, mouse, scrollback and terminal modes after reconnecting,
sleep, sign-out or reboot, different versions of server and viewer, and access
control. The token on a localhost socket is for the experiment only; a real
server should use a named pipe limited to the current user.
