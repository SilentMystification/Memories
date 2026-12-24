@echo off
rem Builds the app for Windows and Linux into dist\. Needs only Docker Desktop.
rem Can be started with a double click.
cd /d "%~dp0..\.."
set DOCKER_BUILDKIT=1
docker build -f packaging/docker/Dockerfile -o dist %* . || (pause & exit /b 1)
echo Built dist\windows\memories.exe and dist\linux\memories
pause
