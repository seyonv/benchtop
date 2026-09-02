# tbrun report: result.json decoded into something you can read.
Output .scratch/report.gif
Set Shell bash
Set FontSize 17
Set Width 1180
Set Height 520
Set Padding 26
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "cd /tmp/benchtop && export PATH=/tmp/benchtop/.demobin:$PATH PS1='$ ' && clear"
Enter
Sleep 1s
Show

Type "./tbrun.py report testdata/interrupted-oracle-result.json"
Sleep 700ms
Enter
Sleep 2s
Screenshot docs/media/report.png
