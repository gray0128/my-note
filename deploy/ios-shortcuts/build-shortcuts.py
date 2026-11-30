#!/usr/bin/env python3
"""Generate and sign the two my-note iOS Shortcuts on macOS using `/usr/bin/shortcuts sign`.

Outputs (gitignored under `deploy/ios-shortcuts/dist/` because signed `.shortcut`
bundles embed the local signer's Apple ID certificate chain):
  1. 发送到 MyNote.shortcut       — Share Sheet (Text / URLs / Images, zero paste prompt)
  2. 推送剪贴板到 MyNote.shortcut — Action Button / Control Center / Back Tap
"""

from __future__ import annotations

import argparse
import plistlib
import shutil
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

OBJECT_REPLACEMENT_CHAR = "\ufffc"
SCRIPTABLE_ACTION_ID = "dk.simonbs.Scriptable.ParameterizedRunScriptIntent"
SCRIPT_NAME = "mynote-clip-push"


def new_uuid() -> str:
    return str(uuid.uuid4()).upper()


def action_output_attachment(output_name: str, output_uuid: str) -> dict:
    return {
        "Value": {
            "OutputName": output_name,
            "OutputUUID": output_uuid,
            "Type": "ActionOutput",
        },
        "WFSerializationType": "WFTextTokenAttachment",
    }


def shortcut_input_attachment() -> dict:
    return {
        "Value": {
            "Type": "ExtensionInput",
        },
        "WFSerializationType": "WFTextTokenAttachment",
    }


def text_token_from_action_output(output_name: str, output_uuid: str) -> dict:
    return {
        "Value": {
            "attachmentsByRange": {
                "{0, 1}": {
                    "OutputName": output_name,
                    "OutputUUID": output_uuid,
                    "Type": "ActionOutput",
                }
            },
            "string": OBJECT_REPLACEMENT_CHAR,
        },
        "WFSerializationType": "WFTextTokenString",
    }


def build_send_actions(source_attachment: dict) -> list[dict]:
    uuid_detect_img = new_uuid()
    uuid_group = new_uuid()
    uuid_resize = new_uuid()
    uuid_convert = new_uuid()
    uuid_run_img = new_uuid()
    uuid_run_txt = new_uuid()
    uuid_endif = new_uuid()
    uuid_notify = new_uuid()

    return [
        # 1. Locale-independent image detection (returns empty list for Text/URL, non-empty for Image/Photo)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.detect.images",
            "WFWorkflowActionParameters": {
                "UUID": uuid_detect_img,
                "WFInput": source_attachment,
            },
        },
        # 2. If Detected Images "Has Any Value" (WFCondition = 100)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "WFCondition": 100,
                "WFControlFlowMode": 0,
                "WFInput": {
                    "Type": "Variable",
                    "Variable": action_output_attachment("Images", uuid_detect_img),
                },
            },
        },
        # 2a. Resize Image: Longest Edge <= 1920 px
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.image.resize",
            "WFWorkflowActionParameters": {
                "UUID": uuid_resize,
                "WFImage": action_output_attachment("Images", uuid_detect_img),
                "WFImageResizeKey": "Longest Edge",
                "WFImageResizeLength": "1920",
            },
        },
        # 2b. Convert Image: JPEG (80%, strip location/EXIF metadata, converts HEIC -> JPEG)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.image.convert",
            "WFWorkflowActionParameters": {
                "UUID": uuid_convert,
                "WFImageCompressionQuality": 0.8,
                "WFImageFormat": "JPEG",
                "WFImagePreserveMetadata": False,
                "WFInput": action_output_attachment("Resized Image", uuid_resize),
            },
        },
        # 2c. Scriptable: Run `mynote-clip-push` silently with Converted Image
        {
            "WFWorkflowActionIdentifier": SCRIPTABLE_ACTION_ID,
            "WFWorkflowActionParameters": {
                "ShowWhenRun": False,
                "UUID": uuid_run_img,
                "fileName": SCRIPT_NAME,
                "parameter": action_output_attachment("Converted Image", uuid_convert),
                "runInApp": False,
            },
        },
        # 3. Otherwise (Text / URL)
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "WFControlFlowMode": 1,
            },
        },
        # 3a. Scriptable: Run `mynote-clip-push` silently with raw text/URL input
        {
            "WFWorkflowActionIdentifier": SCRIPTABLE_ACTION_ID,
            "WFWorkflowActionParameters": {
                "ShowWhenRun": False,
                "UUID": uuid_run_txt,
                "fileName": SCRIPT_NAME,
                "parameter": source_attachment,
                "runInApp": False,
            },
        },
        # 4. End If
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.conditional",
            "WFWorkflowActionParameters": {
                "GroupingIdentifier": uuid_group,
                "UUID": uuid_endif,
                "WFControlFlowMode": 2,
            },
        },
        # 5. Show quiet banner notification with Scriptable output summary
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.notification",
            "WFWorkflowActionParameters": {
                "UUID": uuid_notify,
                "WFNotificationActionBody": text_token_from_action_output("If Result", uuid_endif),
                "WFNotificationActionSound": False,
                "WFNotificationActionTitle": "MyNote 剪贴板",
            },
        },
    ]


def build_share_sheet_shortcut() -> dict:
    return {
        "WFWorkflowActions": build_send_actions(shortcut_input_attachment()),
        "WFWorkflowClientVersion": "2302.0.4",
        "WFWorkflowHasOutputFallback": False,
        "WFWorkflowHasShortcutInputVariables": True,
        "WFWorkflowIcon": {
            "WFWorkflowIconGlyphNumber": 59771,
            "WFWorkflowIconStartColor": 463140863,  # blue
        },
        "WFWorkflowImportQuestions": [],
        "WFWorkflowInputContentItemClasses": [
            "WFStringContentItem",
            "WFURLContentItem",
            "WFRichTextContentItem",
            "WFImageContentItem",
            "WFPhotoMediaContentItem",
            "WFGenericFileContentItem",
        ],
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowOutputContentItemClasses": [],
        "WFWorkflowTypes": [
            "ActionExtension",
            "WFWorkflowTypeShowInSearch",
        ],
    }


def build_clipboard_button_shortcut() -> dict:
    uuid_clip = new_uuid()
    actions = [
        {
            "WFWorkflowActionIdentifier": "is.workflow.actions.getclipboard",
            "WFWorkflowActionParameters": {
                "UUID": uuid_clip,
            },
        },
        *build_send_actions(action_output_attachment("Clipboard", uuid_clip)),
    ]
    return {
        "WFWorkflowActions": actions,
        "WFWorkflowClientVersion": "2302.0.4",
        "WFWorkflowHasOutputFallback": False,
        "WFWorkflowHasShortcutInputVariables": False,
        "WFWorkflowIcon": {
            "WFWorkflowIconGlyphNumber": 59771,
            "WFWorkflowIconStartColor": 431817727,  # teal
        },
        "WFWorkflowImportQuestions": [],
        "WFWorkflowInputContentItemClasses": [
            "WFStringContentItem",
            "WFURLContentItem",
            "WFImageContentItem",
        ],
        "WFWorkflowMinimumClientVersion": 900,
        "WFWorkflowMinimumClientVersionString": "900",
        "WFWorkflowOutputContentItemClasses": [],
        "WFWorkflowTypes": [
            "NCWidget",
            "Watch",
            "WFWorkflowTypeShowInSearch",
        ],
    }


def sign_shortcut(unsigned_plist: Path, signed_output: Path, mode: str) -> None:
    shortcuts_bin = shutil.which("shortcuts")
    if not shortcuts_bin:
        raise RuntimeError("macOS `/usr/bin/shortcuts` CLI is required to sign `.shortcut` files.")
    # `shortcuts sign` delegates to a sandboxed XPC service that cannot write directly
    # to external volumes (e.g. `/Volumes/...`), so sign into `unsigned_plist.parent` first.
    staged_signed = unsigned_plist.parent / f"signed-{signed_output.name}"
    subprocess.run(
        [
            shortcuts_bin,
            "sign",
            "--mode",
            mode,
            "--input",
            str(unsigned_plist),
            "--output",
            str(staged_signed),
        ],
        check=True,
    )
    shutil.copy2(staged_signed, signed_output)
    signed_output.chmod(0o644)


def main() -> int:
    parser = argparse.ArgumentParser(description="Build and sign my-note iOS Shortcuts on macOS.")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parent / "dist",
        help="Output directory for signed .shortcut files (default: deploy/ios-shortcuts/dist)",
    )
    parser.add_argument(
        "--mode",
        choices=["anyone", "people-who-know-me"],
        default="anyone",
        help="Apple signing mode passed to `shortcuts sign` (default: anyone)",
    )
    args = parser.parse_args()

    out_dir: Path = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    targets = [
        ("发送到 MyNote.shortcut", build_share_sheet_shortcut()),
        ("推送剪贴板到 MyNote.shortcut", build_clipboard_button_shortcut()),
    ]

    with tempfile.TemporaryDirectory(prefix="mynote-shortcuts-") as tmp:
        tmp_dir = Path(tmp)
        for filename, payload in targets:
            unsigned_path = tmp_dir / f"unsigned-{filename}"
            with unsigned_path.open("wb") as fh:
                plistlib.dump(payload, fh, fmt=plistlib.FMT_BINARY, sort_keys=True)
            signed_path = out_dir / filename
            sign_shortcut(unsigned_path, signed_path, args.mode)
            size = signed_path.stat().st_size
            print(f"Signed: {signed_path} ({size} bytes)")

    return 0


if __name__ == "__main__":
    sys.exit(main())
