#!/usr/bin/env python3
"""Regenerates ios/LockOn.xcodeproj/project.pbxproj from the files in ios/LockOn/Sources and Resources.
Run after adding/removing Swift files:  python3 ios/tools/gen_pbxproj.py"""
import hashlib, os, pathlib
ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = sorted(p.name for p in (ROOT / "LockOn/Sources").glob("*.swift"))
RES = sorted(p.name for p in (ROOT / "LockOn/Resources").iterdir() if not p.name.startswith("."))

def oid(*k):
    return hashlib.md5("|".join(k).encode()).hexdigest()[:24].upper()

PROJ = oid("project"); TGT = oid("target"); MAIN = oid("maingroup"); PRODG = oid("productsgroup")
APPG = oid("appgroup"); SRCG = oid("srcgroup"); RESG = oid("resgroup"); PRODUCT = oid("product")
SRCPH = oid("srcphase"); RESPH = oid("resphase"); FWPH = oid("fwphase"); SCRIPT = oid("script")
PCL = oid("projcfglist"); TCL = oid("tgtcfglist")
PDBG = oid("projdebug"); PREL = oid("projrelease"); TDBG = oid("tgtdebug"); TREL = oid("tgtrelease")
INFO = oid("infoplist"); BRIDGE = oid("bridge")

L = []
w = L.append
w("// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tclasses = {\n\t};\n\tobjectVersion = 56;\n\tobjects = {\n")
w("\n/* Begin PBXBuildFile section */\n")
for f in SRC:
    w(f"\t\t{oid('bf',f)} /* {f} in Sources */ = {{isa = PBXBuildFile; fileRef = {oid('fr',f)} /* {f} */; }};\n")
for f in RES:
    w(f"\t\t{oid('bf',f)} /* {f} in Resources */ = {{isa = PBXBuildFile; fileRef = {oid('fr',f)} /* {f} */; }};\n")
w("/* End PBXBuildFile section */\n\n/* Begin PBXFileReference section */\n")
w(f"\t\t{PRODUCT} /* LockOn.app */ = {{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = LockOn.app; sourceTree = BUILT_PRODUCTS_DIR; }};\n")
for f in SRC:
    w(f"\t\t{oid('fr',f)} /* {f} */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = {f}; sourceTree = \"<group>\"; }};\n")
for f in RES:
    t = "text.json" if f.endswith(".json") else "file"
    w(f"\t\t{oid('fr',f)} /* {f} */ = {{isa = PBXFileReference; lastKnownFileType = {t}; path = {f}; sourceTree = \"<group>\"; }};\n")
w(f"\t\t{INFO} /* Info.plist */ = {{isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Info.plist; sourceTree = \"<group>\"; }};\n")
w(f"\t\t{BRIDGE} /* LockOn-Bridging-Header.h */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.c.h; path = \"LockOn-Bridging-Header.h\"; sourceTree = \"<group>\"; }};\n")
w("/* End PBXFileReference section */\n\n/* Begin PBXFrameworksBuildPhase section */\n")
w(f"\t\t{FWPH} /* Frameworks */ = {{\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n")
w("/* End PBXFrameworksBuildPhase section */\n\n/* Begin PBXGroup section */\n")
def group(i, name, children, path=None):
    p = f"\t\t\tpath = {path};\n" if path else ""
    n = "" if path else f"\t\t\tname = {name};\n"
    ch = "".join(f"\t\t\t\t{c},\n" for c in children)
    w(f"\t\t{i} /* {name} */ = {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n{ch}\t\t\t);\n{n}{p}\t\t\tsourceTree = \"<group>\";\n\t\t}};\n")
w(f"\t\t{MAIN} = {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n\t\t\t\t{APPG},\n\t\t\t\t{PRODG},\n\t\t\t);\n\t\t\tsourceTree = \"<group>\";\n\t\t}};\n")
group(PRODG, "Products", [PRODUCT])
group(APPG, "LockOn", [SRCG, RESG, INFO, BRIDGE], path="LockOn")
group(SRCG, "Sources", [oid('fr', f) for f in SRC], path="Sources")
group(RESG, "Resources", [oid('fr', f) for f in RES], path="Resources")
w("/* End PBXGroup section */\n\n/* Begin PBXNativeTarget section */\n")
w(f"""\t\t{TGT} /* LockOn */ = {{
\t\t\tisa = PBXNativeTarget;
\t\t\tbuildConfigurationList = {TCL};
\t\t\tbuildPhases = (
\t\t\t\t{SCRIPT} /* Build Rust core */,
\t\t\t\t{SRCPH} /* Sources */,
\t\t\t\t{FWPH} /* Frameworks */,
\t\t\t\t{RESPH} /* Resources */,
\t\t\t);
\t\t\tbuildRules = (
\t\t\t);
\t\t\tdependencies = (
\t\t\t);
\t\t\tname = LockOn;
\t\t\tproductName = LockOn;
\t\t\tproductReference = {PRODUCT} /* LockOn.app */;
\t\t\tproductType = "com.apple.product-type.application";
\t\t}};
/* End PBXNativeTarget section */

/* Begin PBXProject section */
\t\t{PROJ} /* Project object */ = {{
\t\t\tisa = PBXProject;
\t\t\tattributes = {{
\t\t\t\tBuildIndependentTargetsInParallel = 1;
\t\t\t\tLastSwiftUpdateCheck = 1500;
\t\t\t\tLastUpgradeCheck = 1500;
\t\t\t\tTargetAttributes = {{
\t\t\t\t\t{TGT} = {{
\t\t\t\t\t\tCreatedOnToolsVersion = 15.0;
\t\t\t\t\t}};
\t\t\t\t}};
\t\t\t}};
\t\t\tbuildConfigurationList = {PCL};
\t\t\tcompatibilityVersion = "Xcode 14.0";
\t\t\tdevelopmentRegion = en;
\t\t\thasScannedForEncodings = 0;
\t\t\tknownRegions = (
\t\t\t\ten,
\t\t\t\tBase,
\t\t\t);
\t\t\tmainGroup = {MAIN};
\t\t\tproductRefGroup = {PRODG} /* Products */;
\t\t\tprojectDirPath = "";
\t\t\tprojectRoot = "";
\t\t\ttargets = (
\t\t\t\t{TGT} /* LockOn */,
\t\t\t);
\t\t}};
/* End PBXProject section */

/* Begin PBXResourcesBuildPhase section */
\t\t{RESPH} /* Resources */ = {{
\t\t\tisa = PBXResourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
""")
for f in RES:
    w(f"\t\t\t\t{oid('bf',f)} /* {f} in Resources */,\n")
w("\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t};\n/* End PBXResourcesBuildPhase section */\n\n")
script = r'''set -e
CORE="$PROJECT_DIR/../core"
TC=$(grep -E '^TC=' "$CORE/build-ios.sh" | head -1 | cut -d= -f2)
if [ "$PLATFORM_NAME" = "iphonesimulator" ]; then RT=aarch64-apple-ios-sim; else RT=aarch64-apple-ios; fi
CARGO="$HOME/.cargo/bin/cargo"
if [ ! -x "$CARGO" ]; then
  if [ -f "$CORE/target/$RT/release/liblockon_core.a" ]; then echo "warning: cargo not found, using existing liblockon_core.a"; exit 0; fi
  echo "error: cargo not found at $CARGO and no prebuilt lib"; exit 1
fi
cd "$CORE"
# Clean environment: Xcode's SDKROOT etc. break host build scripts.
env -i HOME="$HOME" PATH="$HOME/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin" IPHONEOS_DEPLOYMENT_TARGET=17.0 \
  "$CARGO" $TC build --release --lib --target $RT
'''
esc = script.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
w(f"""/* Begin PBXShellScriptBuildPhase section */
\t\t{SCRIPT} /* Build Rust core */ = {{
\t\t\tisa = PBXShellScriptBuildPhase;
\t\t\talwaysOutOfDate = 1;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
\t\t\t);
\t\t\tinputFileListPaths = (
\t\t\t);
\t\t\tinputPaths = (
\t\t\t);
\t\t\tname = "Build Rust core";
\t\t\toutputFileListPaths = (
\t\t\t);
\t\t\toutputPaths = (
\t\t\t);
\t\t\trunOnlyForDeploymentPostprocessing = 0;
\t\t\tshellPath = /bin/bash;
\t\t\tshellScript = "{esc}";
\t\t\tshowEnvVarsInLog = 0;
\t\t}};
/* End PBXShellScriptBuildPhase section */

/* Begin PBXSourcesBuildPhase section */
\t\t{SRCPH} /* Sources */ = {{
\t\t\tisa = PBXSourcesBuildPhase;
\t\t\tbuildActionMask = 2147483647;
\t\t\tfiles = (
""")
for f in SRC:
    w(f"\t\t\t\t{oid('bf',f)} /* {f} in Sources */,\n")
w("\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t};\n/* End PBXSourcesBuildPhase section */\n\n/* Begin XCBuildConfiguration section */\n")
proj_common = {
    "ALWAYS_SEARCH_USER_PATHS": "NO", "CLANG_ENABLE_MODULES": "YES", "CLANG_ENABLE_OBJC_ARC": "YES",
    "COPY_PHASE_STRIP": "NO", "ENABLE_STRICT_OBJC_MSGSEND": "YES", "GCC_C_LANGUAGE_STANDARD": "gnu17",
    "IPHONEOS_DEPLOYMENT_TARGET": "17.0", "SDKROOT": "iphoneos", "SWIFT_VERSION": "5.0",
    "ENABLE_USER_SCRIPT_SANDBOXING": "NO",
}
def cfg(i, name, settings):
    body = "".join(f"\t\t\t\t{k} = {v};\n" for k, v in sorted(settings.items()))
    w(f"\t\t{i} /* {name} */ = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {{\n{body}\t\t\t}};\n\t\t\tname = {name};\n\t\t}};\n")
cfg(PDBG, "Debug", {**proj_common, "DEBUG_INFORMATION_FORMAT": "dwarf", "ENABLE_TESTABILITY": "YES", "GCC_OPTIMIZATION_LEVEL": "0",
                    "ONLY_ACTIVE_ARCH": "YES", "SWIFT_ACTIVE_COMPILATION_CONDITIONS": "DEBUG", "SWIFT_OPTIMIZATION_LEVEL": '"-Onone"'})
cfg(PREL, "Release", {**proj_common, "DEBUG_INFORMATION_FORMAT": '"dwarf-with-dsym"', "SWIFT_COMPILATION_MODE": "wholemodule", "VALIDATE_PRODUCT": "YES"})
tgt = {
    "CODE_SIGN_STYLE": "Automatic", "DEVELOPMENT_TEAM": '""', "PRODUCT_BUNDLE_IDENTIFIER": "com.mohithgajjela.lockon",
    "PRODUCT_NAME": '"$(TARGET_NAME)"', "INFOPLIST_FILE": "LockOn/Info.plist", "GENERATE_INFOPLIST_FILE": "NO",
    "TARGETED_DEVICE_FAMILY": "1", "SWIFT_OBJC_BRIDGING_HEADER": '"LockOn/LockOn-Bridging-Header.h"',
    "HEADER_SEARCH_PATHS": '"$(PROJECT_DIR)/../core/include"',
    "LIBRARY_SEARCH_PATHS": '"$(PROJECT_DIR)/../core/target/aarch64-apple-ios/release"',
    '"LIBRARY_SEARCH_PATHS[sdk=iphonesimulator*]"': '"$(PROJECT_DIR)/../core/target/aarch64-apple-ios-sim/release"',
    "OTHER_LDFLAGS": '"-llockon_core"', "ARCHS": "arm64", '"EXCLUDED_ARCHS[sdk=iphonesimulator*]"': "x86_64",
    "LD_RUNPATH_SEARCH_PATHS": '"$(inherited) @executable_path/Frameworks"', "ENABLE_USER_SCRIPT_SANDBOXING": "NO",
    "CURRENT_PROJECT_VERSION": "1", "MARKETING_VERSION": "0.1", "SUPPORTS_MACCATALYST": "NO",
}
cfg(TDBG, "Debug", tgt)
cfg(TREL, "Release", tgt)
w("/* End XCBuildConfiguration section */\n\n/* Begin XCConfigurationList section */\n")
for i, a, b, nm in [(PCL, PDBG, PREL, 'PBXProject "LockOn"'), (TCL, TDBG, TREL, 'PBXNativeTarget "LockOn"')]:
    w(f"\t\t{i} /* Build configuration list for {nm} */ = {{\n\t\t\tisa = XCConfigurationList;\n\t\t\tbuildConfigurations = (\n\t\t\t\t{a} /* Debug */,\n\t\t\t\t{b} /* Release */,\n\t\t\t);\n\t\t\tdefaultConfigurationIsVisible = 0;\n\t\t\tdefaultConfigurationName = Release;\n\t\t}};\n")
w(f"/* End XCConfigurationList section */\n\t}};\n\trootObject = {PROJ} /* Project object */;\n}}\n")

out = ROOT / "LockOn.xcodeproj"
out.mkdir(exist_ok=True)
(out / "project.pbxproj").write_text("".join(L))
sch = out / "xcshareddata/xcschemes"
sch.mkdir(parents=True, exist_ok=True)
ref = f'''<BuildableReference BuildableIdentifier = "primary" BlueprintIdentifier = "{TGT}" BuildableName = "LockOn.app" BlueprintName = "LockOn" ReferencedContainer = "container:LockOn.xcodeproj">
            </BuildableReference>'''
(sch / "LockOn.xcscheme").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion = "1500" version = "1.7">
   <BuildAction parallelizeBuildables = "YES" buildImplicitDependencies = "YES">
      <BuildActionEntries>
         <BuildActionEntry buildForTesting = "YES" buildForRunning = "YES" buildForProfiling = "YES" buildForArchiving = "YES" buildForAnalyzing = "YES">
            {ref}
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <TestAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" shouldUseLaunchSchemeArgsEnv = "YES">
   </TestAction>
   <LaunchAction buildConfiguration = "Debug" selectedDebuggerIdentifier = "Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier = "Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle = "0" useCustomWorkingDirectory = "NO" ignoresPersistentStateOnLaunch = "NO" debugDocumentVersioning = "YES" debugServiceExtension = "internal" allowLocationSimulation = "YES">
      <BuildableProductRunnable runnableDebuggingMode = "0">
         {ref}
      </BuildableProductRunnable>
   </LaunchAction>
   <ProfileAction buildConfiguration = "Release" shouldUseLaunchSchemeArgsEnv = "YES" savedToolIdentifier = "" useCustomWorkingDirectory = "NO" debugDocumentVersioning = "YES">
      <BuildableProductRunnable runnableDebuggingMode = "0">
         {ref}
      </BuildableProductRunnable>
   </ProfileAction>
   <AnalyzeAction buildConfiguration = "Debug">
   </AnalyzeAction>
   <ArchiveAction buildConfiguration = "Release" revealArchiveInOrganizer = "YES">
   </ArchiveAction>
</Scheme>
''')
print("wrote", out, len(SRC), "swift files,", len(RES), "resources")
