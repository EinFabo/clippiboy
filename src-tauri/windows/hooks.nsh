; Installer hooks, wired up in tauri.conf.json (bundle.windows.nsis.installerHooks).
; Kept to plain ASCII: NSIS reads a script without BOM in the system code page.

; Runs before anything is copied.
;
; After an update from inside the app, the old ClippiBoy is still on its way
; out: the updater starts this installer first and only then ends the process,
; and taking down capture, audio and the GPU encoder takes a moment. The app
; check that follows (Restart Manager) misses a process in that state, and
; copying over clippiboy.exe then fails with "Error opening file for writing".
;
; So wait here until the file can be opened for writing again - 20 s. In an
; update, a process still holding it then is stuck on its way out: end it,
; by name alone and not with its tree - this installer is its child - and
; give it 5 s. One that even then holds the file is past ending: seen on an
; AMD machine, where processes that had crashed in the graphics driver stayed
; behind with no threads left until Windows restarted, holding clippiboy.exe
; and the DLLs beside it. Windows still lets files held like that be renamed,
; so each is moved aside as <name>.old<n> and the new one goes in beside it.
; The leftovers go with the next update or uninstall, and when the app starts
; once nothing holds them any more.
;
; A setup started by hand leaves a running ClippiBoy to the usual check, which
; asks before it ends it.
!macro NSIS_HOOK_PREINSTALL
  ; From an earlier update, if nothing holds them by now.
  Delete "$INSTDIR\*.old?"
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    Push $R4
    Push $R5
    Push $R6
    Push $R7
    Push $R8
    Push $R9
    ; R7: 0 waiting for the old process to end, 1 after ending it.
    ; R9: tries in this round, 250 ms each.
    StrCpy $R7 0
    StrCpy $R9 0
    clippiboy_wait_for_exe:
      ClearErrors
      FileOpen $R8 "$INSTDIR\${MAINBINARYNAME}.exe" a
      ${IfNot} ${Errors}
        FileClose $R8
        Goto clippiboy_exe_free
      ${EndIf}
      IntOp $R9 $R9 + 1
      ${If} $R7 = 0
      ${AndIf} $R9 >= 80
        ${If} $UpdateMode <> 1
          Goto clippiboy_exe_done
        ${EndIf}
        StrCpy $R7 1
        StrCpy $R9 0
        DetailPrint "Ending the old ${MAINBINARYNAME}.exe, still closing after 20 s"
        nsExec::Exec 'taskkill /F /IM "${MAINBINARYNAME}.exe"'
        Pop $R8
      ${ElseIf} $R7 = 1
      ${AndIf} $R9 >= 20
        !insertmacro CLIPPIBOY_MOVE_ASIDE "${MAINBINARYNAME}.exe"
        Goto clippiboy_exe_free
      ${EndIf}
      Sleep 250
      Goto clippiboy_wait_for_exe
    clippiboy_exe_free:
    ; The DLLs, in an update: whatever still holds one is past ending by now.
    ${If} $UpdateMode = 1
      FindFirst $R5 $R4 "$INSTDIR\*.dll"
      ${DoWhile} $R4 != ""
        ClearErrors
        FileOpen $R8 "$INSTDIR\$R4" a
        ${If} ${Errors}
          !insertmacro CLIPPIBOY_MOVE_ASIDE "$R4"
        ${Else}
          FileClose $R8
        ${EndIf}
        FindNext $R5 $R4
      ${Loop}
      FindClose $R5
    ${EndIf}
    clippiboy_exe_done:
    Pop $R9
    Pop $R8
    Pop $R7
    Pop $R6
    Pop $R5
    Pop $R4
  ${EndIf}
!macroend

; Renames a held file in the install folder to NAME.old<n>, the first free n
; up to 9, so the new one can be written beside it. Uses $R6.
!macro CLIPPIBOY_MOVE_ASIDE NAME
  StrCpy $R6 1
  ${DoWhile} ${FileExists} "$INSTDIR\${NAME}.old$R6"
    IntOp $R6 $R6 + 1
    ${If} $R6 > 9
      ${ExitDo}
    ${EndIf}
  ${Loop}
  ClearErrors
  ${If} $R6 > 9
    SetErrors
  ${Else}
    Rename "$INSTDIR\${NAME}" "$INSTDIR\${NAME}.old$R6"
  ${EndIf}
  ${If} ${Errors}
    DetailPrint "${NAME} is held and cannot be moved aside"
  ${Else}
    DetailPrint "${NAME} is held; moved aside as ${NAME}.old$R6"
  ${EndIf}
!macroend

; Runs after everything is in place.
;
; Downloads from clippiboy.com/get/<ref> are named ...-setup.<ref>.exe, so the
; installer's own file name says which link it came from. Write it down for the
; app, which reads the source out of it (telemetry.rs) - no parsing here. Only
; the first install does: an update runs the plain GitHub installer and must not
; overwrite where someone originally came from.
!macro NSIS_HOOK_POSTINSTALL
  ${IfNot} ${FileExists} "$LOCALAPPDATA\gg.clippiboy.app\install-source.txt"
    Push $R8
    CreateDirectory "$LOCALAPPDATA\gg.clippiboy.app"
    ClearErrors
    FileOpen $R8 "$LOCALAPPDATA\gg.clippiboy.app\install-source.txt" w
    ${IfNot} ${Errors}
      FileWrite $R8 "$EXEFILE"
      FileClose $R8
    ${EndIf}
    Pop $R8
  ${EndIf}
!macroend

; The uninstall's own state, filled in before it removes anything and read at
; its end (both run in the same uninstaller process).
;   ClippiBoyClips   the clip folder, "" when it could not be told
;   ClippiBoyKept    "" or the data folder kept because the clips lie inside
;                    it; "?" when all data was kept, the clip folder unknown
;   ClippiBoyMarker, ClippiBoyConfig, ClippiBoyDefault: where
;                    ClippiBoyReadClips looks, in this order
Var ClippiBoyClips
Var ClippiBoyKept
Var ClippiBoyMarker
Var ClippiBoyConfig
Var ClippiBoyDefault

!include LogicLib.nsh

!macro CLIPPIBOY_FUNCTIONS UN
  ; Push the path, push the folder, call, pop 1 when the path is the folder
  ; or lies below it, else 0. Letter case does not count. When the folder
  ; lies in the user's profile, its part below the profile is looked for
  ; anywhere in the path as well: the profile's name can be misspelt in a
  ; path read from config.json, which this reads in the system code page.
  Function ${UN}ClippiBoyInside
    Exch $R1
    Exch
    Exch $R0
    Push $R2
    Push $R3
    Push $R4
    Push $R5
    StrCpy $R5 0
    ${If} $R0 != ""
      StrLen $R2 $R1
      StrCpy $R3 $R0 $R2
      ${If} $R3 == $R1
        StrCpy $R3 $R0 1 $R2
        ${If} $R3 == ""
        ${OrIf} $R3 == "\"
          StrCpy $R5 1
        ${EndIf}
      ${EndIf}
      StrLen $R2 $PROFILE
      StrCpy $R3 $R1 $R2
      ${If} $R5 = 0
      ${AndIf} $PROFILE != ""
      ${AndIf} $R3 == $PROFILE
        ; The tail, "\AppData\Roaming\ClippiBoy" and the like.
        StrCpy $R1 $R1 "" $R2
        StrLen $R2 $R1
        StrCpy $R4 0
        ${Do}
          StrCpy $R3 $R0 1 $R4
          ${If} $R3 == ""
            ${ExitDo}
          ${EndIf}
          StrCpy $R3 $R0 $R2 $R4
          ${If} $R3 == $R1
            IntOp $R3 $R4 + $R2
            StrCpy $R3 $R0 1 $R3
            ${If} $R3 == ""
            ${OrIf} $R3 == "\"
              StrCpy $R5 1
              ${ExitDo}
            ${EndIf}
          ${EndIf}
          IntOp $R4 $R4 + 1
        ${Loop}
      ${EndIf}
    ${EndIf}
    StrCpy $R0 $R5
    Pop $R5
    Pop $R4
    Pop $R3
    Pop $R2
    Exch
    Pop $R1
    Exch $R0
  FunctionEnd

  ; Sets ClippiBoyClips to the clip folder: from the file the app keeps it in
  ; (UTF-16, written whenever it changes, config.rs), else from config.json,
  ; else - no settings at all, so never changed - the default. "" when there
  ; are settings that cannot be read for it.
  ;
  ; config.json is read with plain string work, as the file is pretty-printed
  ; JSON with that key on a line of its own:
  ;   "clipDir": "C:\\Users\\me\\Videos\\ClippiBoy",
  Function ${UN}ClippiBoyReadClips
    Push $R1
    Push $R2
    Push $R3
    Push $R4
    Push $R5
    Push $R6
    Push $R7
    StrCpy $ClippiBoyClips ""

    ${If} ${FileExists} $ClippiBoyMarker
      ClearErrors
      FileOpen $R1 $ClippiBoyMarker r
      ${IfNot} ${Errors}
        ClearErrors
        FileReadUTF16LE $R1 $R2
        ${IfNot} ${Errors}
          StrCpy $R3 $R2 1
          ${If} $R3 == "${U+FEFF}"
            StrCpy $R2 $R2 "" 1
          ${EndIf}
          ; No line end is written; one added by hand is not part of it.
          ${Do}
            StrCpy $R3 $R2 1 -1
            ${If} $R3 == "$\r"
            ${OrIf} $R3 == "$\n"
              StrCpy $R2 $R2 -1
            ${Else}
              ${ExitDo}
            ${EndIf}
          ${Loop}
          StrCpy $ClippiBoyClips $R2
        ${EndIf}
        FileClose $R1
      ${EndIf}
    ${EndIf}

    ${If} $ClippiBoyClips == ""
      ${If} ${FileExists} $ClippiBoyConfig
        ; R4: "clipDir" lines seen, R5: the value, R7: 1 once one is unreadable.
        StrCpy $R4 0
        StrCpy $R5 ""
        StrCpy $R7 0
        ClearErrors
        FileOpen $R1 $ClippiBoyConfig r
        ${IfNot} ${Errors}
          ${Do}
            ClearErrors
            FileRead $R1 $R2
            ${If} ${Errors}
              ${ExitDo}
            ${EndIf}
            StrCpy $R3 $R2 14
            ${If} $R3 == '  "clipDir": "'
              IntOp $R4 $R4 + 1
              ; Up to the closing quote: "\\" is one backslash, "/" becomes
              ; one, any other escape (or no closing quote) means the line is
              ; not what this expects.
              StrCpy $R5 ""
              StrCpy $R6 14
              ${Do}
                StrCpy $R3 $R2 1 $R6
                ${If} $R3 == ""
                  StrCpy $R7 1
                  ${ExitDo}
                ${EndIf}
                ${If} $R3 == '"'
                  ${ExitDo}
                ${EndIf}
                ${If} $R3 == "\"
                  IntOp $R6 $R6 + 1
                  StrCpy $R3 $R2 1 $R6
                  ${If} $R3 != "\"
                    StrCpy $R7 1
                    ${ExitDo}
                  ${EndIf}
                ${EndIf}
                ${If} $R3 == "/"
                  StrCpy $R3 "\"
                ${EndIf}
                StrCpy $R5 "$R5$R3"
                IntOp $R6 $R6 + 1
              ${Loop}
            ${EndIf}
          ${Loop}
          FileClose $R1
          ; Exactly one readable "clipDir", or it cannot be told.
          ${If} $R4 = 1
          ${AndIf} $R7 = 0
            StrCpy $ClippiBoyClips $R5
          ${EndIf}
        ${EndIf}
      ${ElseIfNot} ${FileExists} "$ClippiBoyConfig.bak"
        ; Only a backup left may hold a folder this cannot read; with no
        ; settings at all, the clip folder was never changed.
        StrCpy $ClippiBoyClips $ClippiBoyDefault
      ${EndIf}
    ${EndIf}

    Pop $R7
    Pop $R6
    Pop $R5
    Pop $R4
    Pop $R3
    Pop $R2
    Pop $R1
  FunctionEnd
!macroend

!ifndef CLIPPIBOY_HOOKS_TEST
  !insertmacro CLIPPIBOY_FUNCTIONS "un."
!endif

; Sets ClippiBoyKept to FOLDER when the clip folder lies inside it.
!macro CLIPPIBOY_KEEP_IF_INSIDE UN FOLDER
  ${If} $ClippiBoyKept == ""
    Push $ClippiBoyClips
    Push "${FOLDER}"
    Call ${UN}ClippiBoyInside
    Pop $R0
    ${If} $R0 = 1
      StrCpy $ClippiBoyKept "${FOLDER}"
    ${EndIf}
  ${EndIf}
!macroend

; What has to happen before anything is removed, for the end of the uninstall.
;
; Tauri's uninstaller removes the identifier's folders in Roaming and Local
; AppData (WebView2 data, ffmpeg, SDL, sealed sign-in, install-source.txt,
; this clip-folder.txt) between the two hooks when "Delete the application
; data" is ticked; ClippiBoy's own folder, %APPDATA%\ClippiBoy, goes at the
; end. The clip folder is the user's and goes with none of them: read it
; now, while its file still exists, and when it lies inside one of those
; folders - or cannot be told - untick the box so that Tauri keeps its
; folders too. Only ClippiBoy's own folder holding it keeps that one alone.
!macro CLIPPIBOY_BEFORE_UNINSTALL UN
  StrCpy $ClippiBoyKept ""
  StrCpy $ClippiBoyMarker "$LOCALAPPDATA\${BUNDLEID}\clip-folder.txt"
  StrCpy $ClippiBoyConfig "$APPDATA\ClippiBoy\config.json"
  StrCpy $ClippiBoyDefault "$VIDEOS\ClippiBoy"
  Call ${UN}ClippiBoyReadClips
  ${If} $DeleteAppDataCheckboxState = 1
    Push $R0
    ${If} $ClippiBoyClips == ""
      StrCpy $ClippiBoyKept "?"
    ${EndIf}
    !insertmacro CLIPPIBOY_KEEP_IF_INSIDE "${UN}" "$LOCALAPPDATA\${BUNDLEID}"
    !insertmacro CLIPPIBOY_KEEP_IF_INSIDE "${UN}" "$APPDATA\${BUNDLEID}"
    ${If} $ClippiBoyKept != ""
      StrCpy $DeleteAppDataCheckboxState 0
    ${EndIf}
    !insertmacro CLIPPIBOY_KEEP_IF_INSIDE "${UN}" "$APPDATA\ClippiBoy"
    Pop $R0
  ${EndIf}
!macroend

; At the end: ClippiBoy's own data folder, if it may go, and where the clips
; are - they stay. No question asked in a silent or passive uninstall.
!macro CLIPPIBOY_AFTER_UNINSTALL WANTED
  ${If} ${WANTED} = 1
  ${AndIf} $ClippiBoyKept == ""
    RmDir /r "$APPDATA\ClippiBoy"
  ${EndIf}
  ${If} $PassiveMode <> 1
    ${If} $ClippiBoyKept == "?"
      MessageBox MB_OK|MB_ICONINFORMATION "ClippiBoy is removed. Its settings and data were kept: they could not be read to check where your clips are. Your clips are untouched.$\r$\n$\r$\nTo remove the rest once your clips are safe, delete these folders yourself:$\r$\n$APPDATA\ClippiBoy$\r$\n$LOCALAPPDATA\${BUNDLEID}" /SD IDOK
    ${ElseIf} $ClippiBoyKept != ""
      MessageBox MB_OK|MB_ICONINFORMATION "ClippiBoy is removed. Its data folder was kept because your clip folder lies inside it:$\r$\n$\r$\n$ClippiBoyClips$\r$\n$\r$\nMove your clips somewhere else first, then delete this folder yourself:$\r$\n$ClippiBoyKept" /SD IDOK
    ${ElseIf} $ClippiBoyClips != ""
      MessageBox MB_OK|MB_ICONINFORMATION "ClippiBoy is removed. Your clips stay where they are:$\r$\n$\r$\n$ClippiBoyClips" /SD IDOK
    ${Else}
      MessageBox MB_OK|MB_ICONINFORMATION "ClippiBoy is removed. Your clips stay in the clip folder you chose in ClippiBoy." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

; Runs before the uninstall removes any file, never during an update.
;
; First the clip folder, as above. Then ClippiBoy Camera: it lives outside
; the install folder (Program Files, HKLM), put there by its own elevated
; setup. When it was installed, that setup takes it away again - one UAC
; prompt - while it still sits in the resources folder. Before that, the same
; setup unelevated takes it off the user's camera list. Declining the prompt
; leaves the camera; the uninstall goes on either way.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro CLIPPIBOY_BEFORE_UNINSTALL "un."
    ; Moved aside by an update (NSIS_HOOK_PREINSTALL); one still held stays.
    Delete "$INSTDIR\*.old?"
  ${EndIf}
  ${If} $UpdateMode <> 1
  ${AndIf} ${FileExists} "$INSTDIR\resources\clippiboy-vcam-setup.exe"
    Push $R8
    SetRegView 64
    ClearErrors
    ReadRegStr $R8 HKLM "SOFTWARE\ClippiBoy\VirtualCamera" "Version"
    SetRegView lastused
    ${IfNot} ${Errors}
      ; Off the user's camera list first, as the user: the app lists it for
      ; good, and a listing without its DLL is a camera that never opens.
      ExecWait '"$INSTDIR\resources\clippiboy-vcam-setup.exe" unlist'
      ExecShellWait "runas" "$INSTDIR\resources\clippiboy-vcam-setup.exe" "uninstall" SW_HIDE
    ${EndIf}
    Pop $R8
  ${EndIf}
!macroend

; Runs at the end of the uninstall, after Tauri's own clean-up.
;
; Start with Windows: the autostart plugin names its HKCU Run value after the
; product ("ClippiBoy"), and Tauri's uninstaller removes that value on every
; uninstall; Windows keeps a second, per-entry on/off record for startup
; items, which goes here. Then ClippiBoy's own data folder, when "Delete the
; application data" was ticked: settings, the clip library's records,
; thumbnails and edit originals, logs. Never during an update.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${PRODUCTNAME}"
    SetShellVarContext current
    ; Unticked in the hook before when Tauri's folders had to stay; then the
    ; kept folder says it.
    ${If} $DeleteAppDataCheckboxState = 1
    ${OrIf} $ClippiBoyKept != ""
      !insertmacro CLIPPIBOY_AFTER_UNINSTALL 1
    ${Else}
      !insertmacro CLIPPIBOY_AFTER_UNINSTALL 0
    ${EndIf}
  ${EndIf}
!macroend
