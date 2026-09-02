# benchtop's full-screen UI: browse the benchmark, read a task, pick a
# harness and a model, and see exactly what will run before it runs.
#
# Note: Escape quits from the task list, so this tape never sends one there.
Output docs/media/hero.gif
Set Shell bash
Set FontSize 14
Set Width 1280
Set Height 720
Set Padding 14
Set Theme "Catppuccin Mocha"
Set Framerate 24
Set TypingSpeed 55ms

Hide
Type "cd /tmp/benchtop && export PATH=/tmp/benchtop/.demobin:$PATH ANTHROPIC_API_KEY=demo-key-not-real PS1='$ ' && clear"
Enter
Sleep 1s
Show

Type "./tbrun.py start -o jobs"
Sleep 500ms
Enter
Sleep 3s

# browse the 89 tasks, hardest last
Down 4
Sleep 1500ms

# the detail tabs: describe -> tests -> solution
Right
Sleep 2s
Right
Sleep 2200ms
Left 2
Sleep 700ms

# filter down to the tasks you care about
Type "/"
Sleep 400ms
Type "torch"
Sleep 900ms
Enter
Sleep 1200ms
Down 3
Sleep 1600ms

# pick a harness, then a model. nothing has run yet.
Enter
Sleep 2s
Down 2
Sleep 1200ms
Enter
Sleep 2s
Down 1
Sleep 1200ms
Enter
Sleep 4s

Hide
Ctrl+C
Sleep 500ms
