"""What the import takes from macOS, one kind after the other, as regular expressions for the end of a path. python3 wanted.py prints them as one, for ranges.py."""
import os,re
one=lambda *names:'(?:'+'|'.join(names)+')'
RES='/Contents/Resources/'
# Apps whose icons are drawn. Their names are also in names.txt, which says for what they stand on Linux
NAMES=[l.split(' = ')[0] for l in open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'names.txt')) if ' = apps:' in l]
APPS='System/(?:Applications|Applications/Utilities|Library/CoreServices|Library/CoreServices/Applications)/'+one(*map(re.escape,NAMES))+'\\.app'
KINDS={
 'fonts':['System/Library/Fonts/(?:SFNS|SFNSMono)\\.ttf','System/Library/Fonts/ADTNumeric\\.ttc'],
 'window-buttons':['PrivateFrameworks/DesignLibrary\\.framework/Versions/A/Resources/Assets\\.car'],
 'symbols':['SFSymbols\\.framework/Versions/A/Resources/CoreGlyphs(?:Private)?\\.bundle'+RES+'Assets\\.car','CoreServices/ControlCenter\\.app'+RES+'Assets\\.car'],
 'sounds':['SystemSounds/(?:system/(?:Screen Capture|Grab|Volume Mount|Volume Unmount)|dock/[^/]+|finder/[^/]+)\\.aif','SystemSounds/system/media_handoff\\.caf','System/Library/Sounds/[^/]+\\.aiff','CoreServices/Finder\\.app'+RES+'Invitation\\.aiff','BezelServices\\.loginPlugin'+RES+'volume\\.aiff'],
 'user-pictures':['Library/User Pictures/[^/]+/[^/]+\\.heic'],
 'dialogs':['CoreWLANKit\\.framework/Versions/A/Resources/Assets\\.car','BluetoothUIServer\\.app'+RES+'BluetoothIcon\\.png','CoreTypes\\.bundle'+RES+'Assets\\.car','IOStorageFamily\\.kext'+RES+'Removable\\.icns',
    'CoreTypes\\.bundle'+RES+one('com\\.apple\\.imac-2021-blue','com\\.apple\\.macbookpro-16-2021-space-gray')+'\\.icns',
    'CoreServices/loginwindow\\.app'+RES+'(?:LogOut|Restart|ShutDown)\\.tiff'],
 'capture':['usr/sbin/screencapture','cursors/screenshotwindow/(?:cursor\\.pdf|info\\.plist)'],
 'icons':[APPS+'/Contents/(?:Info\\.plist|Resources/Assets\\.car|Resources/[^/]*Icon[^/]*\\.icns)','CoreTypes\\.bundle'+RES+'(?:(?:Full)?TrashIcon\\.icns|Assets\\.car)'],
 # The pictures in the pages. The icons beside them are drawn from the symbols
 # Setup Assistant has the large pictures of light and dark, for the first start
 'settings':['SFSymbols\\.framework/Versions/A/Resources/CoreGlyphs(?:Private)?\\.bundle'+RES+'Assets\\.car','ExtensionKit/Extensions/(?:Appearance|DisplaysExt)\\.appex'+RES+'Assets\\.car','CoreServices/Setup Assistant\\.app'+RES+'Assets\\.car'],
 'wallpapers':['System/Library/Wallpapers/\\.default/DefaultAerial\\.jpg','NeptuneOneWallpaper\\.appex'+RES+'Tahoe(?:Light|Dark)\\.heic'],
 # 280 MB. A kind of its own, so that whoever has the others can fetch it alone
 'more-wallpapers':['System/Library/Desktop Pictures/[^/]+\\.heic'],
}
USUAL=list(KINDS)
def kind(path): return [k for k,v in KINDS.items() if any(re.search('(?:^|/)?'+x+'$',path) for x in v)]
if __name__=='__main__': print(one(*(x for v in KINDS.values() for x in v)))
