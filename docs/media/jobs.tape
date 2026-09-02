# The jobs view: every run you have done, its score, and the same decoded
# report `tbrun report` prints - without leaving the UI.
#
# Note: Escape quits from either view, so this tape uses Ctrl+C to exit.
Output docs/media/jobs.gif
Set Shell bash
Set FontSize 14
Set Width 1280
Set Height 640
Set Padding 14
Set Theme "Catppuccin Mocha"
Set Framerate 24
Set TypingSpeed 55ms

Hide
Type "cd /tmp/benchtop && export PATH=/tmp/benchtop/.demobin:$PATH PS1='$ ' && clear"
Enter
Sleep 1s
Show

Type "./tbrun.py start -o jobs"
Sleep 500ms
Enter
Sleep 2500ms

Tab
Sleep 2500ms
Down
Sleep 2000ms
Down 2
Sleep 2000ms
Down
Sleep 3000ms
Down
Sleep 4000ms

Hide
Ctrl+C
Sleep 500ms
