; Opens evalora:// links in the app. `dx` adds this file to its installer script.

Section "-Links"
    WriteRegStr SHCTX "Software\Classes\evalora" "" "URL:Evalora"
    WriteRegStr SHCTX "Software\Classes\evalora" "URL Protocol" ""
    WriteRegStr SHCTX "Software\Classes\evalora\DefaultIcon" "" '"$INSTDIR\evalora.exe",0'
    WriteRegStr SHCTX "Software\Classes\evalora\shell\open\command" "" '"$INSTDIR\evalora.exe" "%1"'
SectionEnd

Section "un.Links"
    DeleteRegKey SHCTX "Software\Classes\evalora"
SectionEnd
