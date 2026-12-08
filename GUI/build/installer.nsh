; FragHub additions to the Windows installer script. electron-builder reads this file by itself
; (nsis.include option, default file build/installer.nsh). The electron-builder NSIS templates are also
; modified at each build by build_all.py (patch_nsis_templates).

; Application folder prepared by electron-builder: its files are copied one by one by NSIS
!define FRAGHUB_APP_DIR "${PROJECT_DIR}\dist_electron\win-unpacked"

