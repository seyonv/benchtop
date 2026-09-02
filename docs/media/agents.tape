# tbrun agents: which harness names mean a model is involved, and which do not.
Output .scratch/agents.gif
Set Shell bash
Set FontSize 17
Set Width 1180
Set Height 590
Set Padding 26
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "cd /tmp/benchtop && export PATH=/tmp/benchtop/.demobin:$PATH PS1='$ ' && clear"
Enter
Sleep 1s
Show

Type "./tbrun.py agents"
Sleep 700ms
Enter
Sleep 2s
Screenshot docs/media/agents.png
