@echo off
rem Rain fix: double-click, before or after starting the game. It asks for a season (Enter = Regular,
rem which follows the in-game month), then shows the weather here. Keep this window open while you play; it closes with
rem the game. Nothing on disk is changed: closing the game undoes it all.
rem
rem Skip the questions: weather-fix.cmd -Season summer -Wetter   (seasons: winter, spring, summer, autumn, calendar, game;
rem leave out -Wetter for the game's own short showers)
rem A fork whose exe is not larp.exe: weather-fix.cmd -Process <its name without .exe>
title Rain fix
set ASK=-Season ask
echo.%* | find /i "-season" >nul && set ASK=
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\weather-probe.ps1" -Fix -Dashboard %ASK% %*
pause
