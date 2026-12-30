#!/usr/bin/env python3
"""Build Phase 3's native app using CLI tools; no Xcode project/GUI required.

Private preview embeds the exact qualified Phase 2 archive. No account, game,
cache, or installed prefix is copied. Uses the tracked owner artwork by default; --icon accepts an ICNS override.
The bundle is named Recall; its identifier and data folder keep their original values.
"""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import shutil
import subprocess
import tarfile
import tempfile
from build_portable_setup import MINIMUM_MACOS, build as build_setup, pipeline_info
import discord_translations
from derive_runtime import archive_minimum, check_archive, format_macos, parse_macos

ROOT=Path(__file__).resolve().parents[1]
# The bundle and executable name players see; Brand.swift holds the in-app
# copy. The bundle identifier keeps its original value so updates carry over.
APP_NAME='Recall'
APP_BUILD='87'
# Overwatch's voice chat runs under this app's microphone permission (Microphone.swift); the
# hardened runtime gives an app signed without the entitlement silence, with no prompt.
ENTITLEMENTS={'com.apple.security.device.audio-input':True}
MICROPHONE_USAGE='Voice chat in Overwatch uses your microphone.'
COPYRIGHT='Independent community project. Not affiliated with or endorsed by Blizzard Entertainment or Apple.'
# Recall's languages besides English (Localization.swift): app/Resources/Localizations/<language>.json
# holds the translations of the app's strings (Localizable) and of these Info.plist strings.
LOCALIZATIONS=ROOT/'app/Resources/Localizations'
INFO_STRINGS={'NSMicrophoneUsageDescription':MICROPHONE_USAGE,'NSHumanReadableCopyright':COPYRIGHT}
# LogsReadme.md: Save Logs' guide for engineers and AI assistants (LogBundle.swift).
RESOURCES=('MosaicLogo.png','LinkedInMark.png','AuthorPhoto.jpg','Wordmark.png','WordmarkDark.png','LogsReadme.md')
def run(*args):subprocess.run([str(a) for a in args],check=True)
def localize(resources):
    """English (the strings in the code), then each translation as <language>.lproj with
    Localizable.strings and InfoPlist.strings, binary property lists as Xcode writes them.
    Returns the languages, for CFBundleLocalizations."""
    languages=['en']
    (resources/'en.lproj').mkdir()
    (resources/'en.lproj/Localizable.strings').write_bytes(plistlib.dumps({},fmt=plistlib.FMT_BINARY))
    for source in sorted(LOCALIZATIONS.glob('*.json')):
        table=json.loads(source.read_text())
        table=discord_translations.merge(source,table)  # the Discord card's own table (scripts/discord_translations.py)
        folder=resources/(source.stem+'.lproj');folder.mkdir()
        (folder/'Localizable.strings').write_bytes(plistlib.dumps(table['Localizable'],fmt=plistlib.FMT_BINARY))
        info={key:table['InfoPlist'][english] for key,english in INFO_STRINGS.items() if english in table['InfoPlist']}
        (folder/'InfoPlist.strings').write_bytes(plistlib.dumps(info,fmt=plistlib.FMT_BINARY))
        languages.append(source.stem)
    return languages
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def check_engine(kind,engine,archive):
    """Refuse an engine archive release.json doesn't pin, or one the app couldn't use."""
    # The app installs and launches only the engines release.json names, tested with this code. The
    # messages say what to do, for contributors building from a public checkout (DEVELOPMENT.md).
    if not archive.is_file():
        raise ValueError(f"No {kind} engine archive at {archive}. Copy {engine['archive']} (engine {engine['version']}) "
                         "there from Recall.app/Contents/Resources in the Recall release that matches this checkout. --runtime-archive names the default engine's; the other lies beside it.")
    if (found:=sha(archive))!=engine['sha256']:
        try:holds=f"engine {check_archive(archive)['version']}"
        except Exception:holds='no engine this build can read'
        raise ValueError(f"{archive} holds {holds} (SHA-256 {found}), but app/Resources/release.json pins engine "
                         f"{engine['version']} (SHA-256 {engine['sha256']}). Use the {engine['archive']} from "
                         'Recall.app/Contents/Resources in the Recall release that matches this checkout. To try your own engine '
                         'in a personal build, set its archive, version and SHA-256 in release.json to match it; never ship that build.')
    # The worker rejects any file its manifest does not list, so check before shipping.
    manifest=check_archive(archive)
    if manifest['version']!=engine['version']:
        raise ValueError(f"{archive.name} says it is engine {manifest['version']}, but release.json pins {engine['version']}: "
                         'set the version to the one in the archive\'s runtime.json.')
    # portable_engine.h: an engine that doesn't say its kind is a rosetta engine.
    if manifest.get('engine','rosetta')!=kind:raise ValueError(f"{archive.name} is not a {kind} engine.")
    # Every engine binary must open on the app's minimum macOS (derive_runtime.py --minimum-macos re-stamps them).
    # An engine stamped older (1.1's 15.0) is fine: the app is what refuses older macOS.
    newest,declared=archive_minimum(archive)
    if newest>parse_macos(MINIMUM_MACOS) or parse_macos(declared)>parse_macos(MINIMUM_MACOS):
        raise ValueError(f'{archive.name} needs macOS {format_macos(newest)} (manifest: {declared}); the app supports {MINIMUM_MACOS}')
def copy_licenses(archive,target):
    """The notices of an engine, from the archive's unpacked folder beside it or the verified archive itself."""
    unpacked=archive.with_suffix('').with_suffix('')
    if (unpacked/'licenses').exists():shutil.copytree(unpacked/'licenses',target);return
    with tarfile.open(archive) as tar:
        for member in tar.getmembers():
            if member.isfile() and member.name.startswith('licenses/') and '..' not in Path(member.name).parts:
                path=target/Path(member.name).relative_to('licenses')
                path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(tar.extractfile(member).read())
def build(output,workspace,runtime_archive,icon=None,identity=None,preview=False):
    release=json.loads((ROOT/'app/Resources/release.json').read_text())
    # A preview build (never released) accepts --preview-state and the other preview arguments.
    if preview:release['distribution']='private-preview'
    engines=release.get('engines') or {'fex':{'version':release['runtimeVersion'],'archive':release['runtimeArchive'],'sha256':release['runtimeSHA256']}}
    # The runtime fields (read by the release scripts) and the engine list must name the same default engine.
    default=engines[release.get('defaultEngine','fex')]
    if (default['version'],default['archive'],default['sha256'])!=(release['runtimeVersion'],release['runtimeArchive'],release['runtimeSHA256']):
        raise ValueError("release.json's runtime fields and its default engine differ.")
    # The default engine is --runtime-archive; the other lies beside it under its own name.
    archives={kind:runtime_archive if engine is default else runtime_archive.with_name(engine['archive']) for kind,engine in engines.items()}
    for kind,engine in engines.items():check_engine(kind,engine,archives[kind])
    native=workspace/'dxmt-source/src/winemetal/unix'
    # Compile only the exact accepted pipeline source, not an arbitrary checkout. Checked before
    # anything is written, so a refused build leaves no partial bundle behind.
    accepted={'pipeline_cache.c': 'bfcc6e0772d6574a9d2ca73d63aeab478c41b1c18f6df02997bdbbdf55de06de', 'pipeline_cache.h': '5e4558226c4e4144af5f199ffd435f6c94b04ff3c9f17714605eabc0abaea16f', 'pipeline_recipe.c': '47c3c7bbb4f9286c38de1316a7bc47300faad79dc0ae40be86292da93e889dc6', 'pipeline_recipe.h': '40f4193da8270d9f3f60b8306fa6f0680f3cf226e7e307625c7a795020f18af2'}
    sources=('pipeline_cache.c','pipeline_cache.h','pipeline_recipe.c','pipeline_recipe.h')
    for name in sources:
        if not (native/name).is_file() or sha(native/name)!=accepted[name]:
            problem="isn't there" if not (native/name).is_file() else 'differs from the one this app was tested with'
            raise ValueError(f'The shader preparation source {native/name} {problem}. Prepare it once with '
                             'scripts/build_portable_dxmt.py --workspace <folder> --source-only, then pass the same folder with --workspace.')
    if output.exists():raise ValueError(f'{output} already exists. Choose a new --output: earlier builds are kept, never overwritten.')
    helpers=output/'Contents/Helpers';resources=output/'Contents/Resources';macos=output/'Contents/MacOS'
    for directory in (helpers,resources,macos):directory.mkdir(parents=True)
    build_setup(helpers/'ow2-setup',ROOT/'runtime/toolchains/libarchive-3.7.7')
    shutil.move(helpers/'ow2-setup.build.json',output.parent/'worker-build.json')
    run('/usr/bin/swiftc','-file-prefix-map',str(ROOT)+'=/ow2-source','-O','-target','arm64-apple-macos'+MINIMUM_MACOS,'-parse-as-library',*sorted((ROOT/'app/Sources').rglob('*.swift')),'-o',macos/APP_NAME)
    run('/usr/bin/swiftc','-file-prefix-map',str(ROOT)+'=/ow2-source','-O','-target','arm64-apple-macos'+MINIMUM_MACOS,ROOT/'scripts/portable_pipeline.swift',*pipeline_info(output.parent),'-o',helpers/'ow2-pipeline')
    run('/usr/bin/clang','-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-arch','x86_64','-mmacosx-version-min='+MINIMUM_MACOS,'-x','objective-c','-fblocks','-fno-objc-arc','-DDXMT_PIPELINE_CACHE_OFFLINE_TOOL','-O2','-dynamiclib',native/'pipeline_recipe.c',native/'pipeline_cache.c','-framework','Foundation','-framework','Metal','-framework','QuartzCore','-install_name','@rpath/libpipeline_prepare.dylib','-o',helpers/'libpipeline_prepare.dylib')
    run('/usr/bin/clang','-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-arch','x86_64','-mmacosx-version-min='+MINIMUM_MACOS,'-x','objective-c','-fblocks','-fobjc-arc','-DDXMT_PIPELINE_CACHE_OFFLINE_TOOL','-O2','-I',native,ROOT/'scripts/pipeline_prepare.m','-x','none',helpers/'libpipeline_prepare.dylib','-Wl,-rpath,@executable_path',*pipeline_info(output.parent),'-framework','Foundation','-framework','Metal','-o',helpers/'pipeline-prepare')
    # Warms the game app's own shader cache from the learned pipelines (portable_pipeline.swift).
    run('/usr/bin/clang','-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-arch','x86_64','-mmacosx-version-min='+MINIMUM_MACOS,'-x','objective-c','-fblocks','-fno-objc-arc','-O2','-I',native,ROOT/'scripts/pipeline_warm.m','-x','none',helpers/'libpipeline_prepare.dylib','-Wl,-rpath,@executable_path','-framework','Foundation','-framework','Metal','-o',helpers/'pipeline-warm')
    # Settings › General › Controller › Check (ControllerCheck.swift) runs this with the runtime's Wine.
    mingw=ROOT/'runtime/toolchains/llvm-mingw-20251216-ucrt-macos-universal/bin/x86_64-w64-mingw32-clang'
    if not mingw.exists():raise ValueError(f'The controller check needs the pinned LLVM-MinGW at {mingw.parent.parent}.')
    run(mingw,'-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-O2','-Wall',ROOT/'scripts/controller_check.c','-lxinput1_4','-lsetupapi','-lhid','-o',resources/'controller_check.exe')
    # Settings › Audio › Headphone surround › Settings…' live preview (SurroundSettings.swift,
    # scripts/surround_preview.c, from SteamDriver): the fitted model with the player's settings, played
    # natively; Save bakes the file Wine loads. Its head table (MIT KEMAR, licenses/MIT-KEMAR-HRTF.txt)
    # goes in Resources/Surround; the test sound is made by the helper itself.
    run('/usr/bin/clang','-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-O2','-arch','arm64','-mmacosx-version-min='+MINIMUM_MACOS,'-I',ROOT/'scripts',
        ROOT/'scripts/surround_preview.c','-framework','AudioToolbox','-o',helpers/'surround_preview')
    (resources/'Surround').mkdir()
    shutil.copy2(ROOT/'app/Resources/Surround/kemar.head',resources/'Surround/kemar.head')
    # The fitted filters Wine plays unless the player saved their own (SurroundSettings.filters): Wine's
    # driver has none built in. Baked by the preview from app/Resources/Surround/fitted.json.
    fitted=[f'{knob}={value}' for knob,value in json.loads((ROOT/'app/Resources/Surround/fitted.json').read_text()).items()]
    run(helpers/'surround_preview',resources/'Surround/kemar.head',*fitted,'--bake='+str(resources/'Surround/surround-fitted.sdsurr'))
    rosetta=helpers/'Rosetta Check.app/Contents';(rosetta/'MacOS').mkdir(parents=True)
    source=output.parent/'rosetta-check.c';source.write_text('int main(void) { return 0; }\n')
    run('/usr/bin/clang','-ffile-prefix-map='+str(ROOT)+'=/ow2-source','-arch','x86_64','-mmacosx-version-min='+MINIMUM_MACOS,source,'-o',rosetta/'MacOS/RosettaCheck')
    (rosetta/'Info.plist').write_bytes(plistlib.dumps({'CFBundleIdentifier':'org.overwatch2mac.rosetta-check','CFBundleExecutable':'RosettaCheck','CFBundleName':'Rosetta Check','CFBundlePackageType':'APPL','LSUIElement':True,'LSMinimumSystemVersion':MINIMUM_MACOS}))
    for kind,engine in engines.items():run('/bin/cp','-c',archives[kind],resources/engine['archive'])
    (resources/'release.json').write_text(json.dumps(release,indent=2,ensure_ascii=False)+'\n')
    shutil.copy2(ROOT/'docs/candidate-parity-contract.json',resources/'candidate-parity-contract.json')
    # Notices from the actual reviewed runtime; kept readable without extraction.
    for kind,engine in engines.items():
        copy_licenses(archives[kind],resources/'Licenses' if engine is default else resources/'Licenses'/f'{kind.capitalize()} engine')
    shutil.copy2(ROOT/'licenses/PROJECT-APACHE-2.0',resources/'PROJECT-LICENSE.txt')
    shutil.copy2(ROOT/'licenses/PROJECT-NOTICE',resources/'NOTICE.txt')
    shutil.copy2(ROOT/'licenses/GITHUB-MARK-NOTICE.txt',resources/'GITHUB-MARK-NOTICE.txt')
    shutil.copy2(ROOT/'licenses/PROJECT-LINKS-NOTICE.txt',resources/'PROJECT-LINKS-NOTICE.txt')
    shutil.copy2(ROOT/'licenses/NOTO-SANS-OFL.txt',resources/'NOTO-SANS-OFL.txt')
    shutil.copy2(ROOT/'licenses/DESIGN-ICONS-NOTICE.txt',resources/'DESIGN-ICONS-NOTICE.txt')
    for name in RESOURCES:
        shutil.copy2(ROOT/'app/Resources'/name,resources/name)
    for path in sorted((ROOT/'app/Resources/Discord').glob('*.*')):shutil.copy2(path,resources/path.name)  # the Discord feature's pictures, fonts and icons
    for name in ('Fredoka.woff2','RecallIcon.png','AppIcon.png'):shutil.copy2(ROOT/'app/Resources/Bunni'/name,resources/name)  # Bunni's look: the sticker's font, Recall's own icon, the icon the neutral logo is made from
    shutil.copy2(ROOT/'licenses/FREDOKA-OFL.txt',resources/'FREDOKA-OFL.txt')
    languages=localize(resources)
    if icon:shutil.copy2(icon,resources/'AppIcon.icns')
    else:
        iconset=output.parent/'AppIcon.iconset'
        run('/usr/bin/swift',ROOT/'scripts/app_icon.swift',ROOT/'app/Resources/Bunni/AppIcon.png',iconset)  # Bunni's pink icon
        run('/usr/bin/iconutil','-c','icns',iconset,'-o',resources/'AppIcon.icns')
    (output/'Contents/Info.plist').write_bytes(plistlib.dumps({'CFBundleIdentifier':'org.overwatch2mac.launcher','CFBundleExecutable':APP_NAME,'CFBundleName':APP_NAME,'CFBundleDisplayName':APP_NAME,'CFBundlePackageType':'APPL','CFBundleShortVersionString':release['appVersion'],'CFBundleVersion':APP_BUILD,'CFBundleIconFile':'AppIcon','LSMinimumSystemVersion':MINIMUM_MACOS,'NSHighResolutionCapable':True,'LSMultipleInstancesProhibited':True,'NSPrincipalClass':'NSApplication','NSMicrophoneUsageDescription':MICROPHONE_USAGE,'NSHumanReadableCopyright':COPYRIGHT,'CFBundleDevelopmentRegion':'en','CFBundleLocalizations':languages}))
    for binary in (helpers/'libpipeline_prepare.dylib',helpers/'pipeline-prepare',helpers/'pipeline-warm',helpers/'surround_preview'):
        run('/usr/bin/strip','-S','-x',binary)
    if identity:
        for binary in (helpers/'ow2-setup',helpers/'ow2-pipeline',helpers/'libpipeline_prepare.dylib',helpers/'pipeline-prepare',helpers/'pipeline-warm',helpers/'surround_preview',rosetta.parent):
            run('/usr/bin/codesign','--force','--options','runtime','--timestamp','--sign',identity,binary)
        with tempfile.TemporaryDirectory() as folder:
            entitlements=Path(folder)/'app.entitlements';entitlements.write_bytes(plistlib.dumps(ENTITLEMENTS))
            run('/usr/bin/codesign','--force','--options','runtime','--timestamp','--entitlements',entitlements,'--sign',identity,output)
        run('/usr/bin/codesign','--verify','--deep','--strict',output)
    else:
        # A personal build (no --identity) still gets a whole-bundle ad hoc signature under the app's
        # bundle identifier: the linker's own signature (identifier "Recall", Info.plist not bound, no
        # sealed resources) is not a valid bundle signature, and macOS's privacy settings could never
        # match it, so Input Monitoring stayed "Waiting for permission" however often it was allowed.
        # An ad hoc signature changes with every build: allow the new build again after rebuilding.
        for binary in (helpers/'ow2-setup',helpers/'ow2-pipeline',helpers/'libpipeline_prepare.dylib',helpers/'pipeline-prepare',helpers/'pipeline-warm',helpers/'surround_preview',rosetta.parent):
            run('/usr/bin/codesign','--force','--sign','-',binary)
        run('/usr/bin/codesign','--force','--sign','-','--identifier','org.overwatch2mac.launcher',output)
        run('/usr/bin/codesign','--verify','--deep','--strict',output)
    proof={'app_version':release['appVersion'],'app_build':APP_BUILD,'distribution':release['distribution'],'languages':languages,'candidate_contract_sha256':sha(resources/'candidate-parity-contract.json'),'runtime_sha256':sha(resources/release['runtimeArchive']),'engines':{kind:sha(resources/engine['archive']) for kind,engine in engines.items()},'pipeline_sources':{name:sha(native/name) for name in sources},'source_files':{str(p.relative_to(ROOT)):sha(p) for p in sorted((ROOT/'app').rglob('*')) if p.is_file()},'signed':bool(identity),'files':{str(p.relative_to(output)):sha(p) for p in output.rglob('*') if p.is_file()}}
    output.with_suffix('.build.json').write_text(json.dumps(proof,indent=2)+'\n')
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--output',type=Path,required=True);p.add_argument('--workspace',type=Path,default=ROOT/'runtime/phase-2');p.add_argument('--runtime-archive',type=Path,help="default: runtime/<release.json's runtimeArchive>, where DEVELOPMENT.md's quick start copies it");p.add_argument('--icon',type=Path);p.add_argument('--identity')
    p.add_argument('--preview',action='store_true',help='private-preview build: accepts --preview-state; never release it')
    a=p.parse_args()
    if not a.runtime_archive:a.runtime_archive=ROOT/'runtime'/json.loads((ROOT/'app/Resources/release.json').read_text())['runtimeArchive']
    try:build(a.output.resolve(),a.workspace.resolve(),a.runtime_archive.resolve(),a.icon,a.identity,a.preview)
    except ValueError as error:raise SystemExit(f'build_native_app.py: {error}')
