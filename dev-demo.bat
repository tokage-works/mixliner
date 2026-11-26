@echo off
rem rekordbox のない環境で、デモの DB を読む debug 版を起動する（npm run dev:demo）。
rem ダブルクリックで動く。引数はそのまま渡す（例：dev-demo.bat --reset）。
chcp 65001 > nul
setlocal
rem ドライブ文字を大文字にそろえる。大文字小文字が変わると、ビルドが全部やり直しになるため
set "drive=%~d0"
for %%a in (A B C D E F G H I J K L M N O P Q R S T U V W X Y Z) do if /i "%drive%"=="%%a:" set "drive=%%a:"
cd /d "%drive%%~p0"
call npm run dev:demo -- %*
if errorlevel 1 pause
