# Renders assets/demo.gif. Needs pot and git on PATH and network access.
# vhs assets/demo.tape
Output assets/demo.gif
Set Shell bash
Set FontSize 15
Set Width 1200
Set Height 560
Set Padding 24
Set TypingSpeed 35ms
Set Theme "Catppuccin Mocha"

Hide
Type "rm -rf /tmp/pot-demo && mkdir -p /tmp/pot-demo && cd /tmp/pot-demo && export XDG_DATA_HOME=/tmp/pot-demo/data POT_QUIET=1 PS1='$ ' && clear"
Enter
Show

Type "git clone -q https://gitlab.techtailors.net/slopkit/demos/stack.git && cd stack"
Enter
Wait /\$$/
Sleep 500ms
Type "pot new fix-login --profile demo"
Enter
Wait /\$$/
Sleep 1s
Type "pot new add-billing --profile demo"
Enter
Wait /\$$/
Sleep 1s
Type "clear && pot status"
Enter
Wait /\$$/
Sleep 4s

Hide
Type "cd / && rm -rf /tmp/pot-demo"
Enter
