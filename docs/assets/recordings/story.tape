Output docs/assets/recordings/story.gif
Output "/tmp/langspan-story.mp4"
Set Shell bash
Set Columns 100
Set Rows 30
Set FontSize 15
Set Framerate 10
Set Padding 16
Set TypingSpeed 45ms
Set WindowBar Colorful
Hide
Type "source docs/assets/recordings/demo.sh"
Enter
Wait+Line@300s /^\$\s*$/
Show
Sleep 600ms
Type "langspan"
Enter
Wait+Screen@20s /Connect them\?/
Sleep 1.2s
Type "1"
Wait+Screen@30s /Connected Claude Code/
Sleep 1s
Type "/swarm add dark mode"
Sleep 400ms
Enter
Wait+Screen@60s /write refused/
Sleep 1.5s
Up
Sleep 400ms
Right
Sleep 500ms
Enter
Wait+Screen@20s /editing now: .?src.theme\.css/
Sleep 2.5s
Wait+Screen@60s /check recorded/
Wait+Screen@60s /landed/
Sleep 2.5s
Hide
Ctrl+C
Type "command langspan swarm stop; pkill -f $STORY_BASE; rm -rf $STORY_BASE"
Enter
Sleep 2s
