# tbrun's pre-flight banner: what harbor is actually about to run.
Output .scratch/preflight.gif
Set Shell bash
Set FontSize 17
Set Width 1180
Set Height 460
Set Padding 26
Set Theme "Catppuccin Mocha"
Set TypingSpeed 45ms

Hide
Type "cd /tmp/benchtop && export PATH=/tmp/benchtop/.demobin:$PATH ANTHROPIC_API_KEY=demo-key-not-real PS1='$ ' && clear"
Enter
Sleep 1s
Show

Type "./tbrun.py run -a terminus-2 -m claude-sonnet-5 -n 4 -o jobs"
Sleep 700ms
Enter
Wait+Screen@20s /Proceed/
Sleep 1s
Screenshot docs/media/preflight.png
Hide
Ctrl+C
