#!/usr/bin/env bash
# make-altstore-source.sh — Emit the AltStore/SideStore source JSON.
#
# Users add the hosted JSON's URL in SideStore/AltStore; the store app then
# re-signs and installs the .ipa with the user's own free Apple ID. The
# JSON itself is static and can live anywhere over HTTPS — the repo's raw
# URL works, as does any static host.
#
# Usage: ./make-altstore-source.sh <version> <ipa-download-url> [ipa-path]
#   ./make-altstore-source.sh 0.2.0 https://github.com/HiveTalk/hushroom/releases/download/v0.2.0/Hushroom.ipa dist/Hushroom.ipa
set -euo pipefail

VERSION="${1:?version required}"
URL="${2:?ipa download url required}"
IPA="${3:-dist/Hushroom.ipa}"

if [ -f "$IPA" ]; then
    SIZE=$(stat -f %z "$IPA")
else
    SIZE=0
    echo "warning: $IPA not found — size will be 0, fix before publishing" >&2
fi

DATE=$(date -u +%Y-%m-%d)

cat > "$(dirname "$IPA")/altstore-source.json" <<JSON
{
  "name": "Hushroom",
  "identifier": "org.hivetalk.hushroom.source",
  "subtitle": "Sovereign Cordn MLS messenger",
  "description": "Hushroom is an end-to-end encrypted messenger built on Cordn MLS and Nostr. No Apple account is needed beyond the free one SideStore/AltStore signs with on your own device.",
  "iconURL": "https://raw.githubusercontent.com/HiveTalk/hushroom/main/ios/Assets.xcassets/AppIcon.appiconset/AppIcon.png",
  "tintColor": "8A5CF6",
  "apps": [
    {
      "name": "Hushroom",
      "bundleIdentifier": "org.hivetalk.hushroom",
      "developerName": "HiveTalk",
      "subtitle": "Sovereign Cordn MLS messenger",
      "localizedDescription": "End-to-end encrypted messaging with Cordn MLS:\\n\\n• Sovereign identity — your keys never leave the device\\n• Encrypted rooms and direct messages\\n• Voice and video calls over LiveKit E2EE\\n• No phone number, no email, no account server",
      "iconURL": "https://raw.githubusercontent.com/HiveTalk/hushroom/main/ios/Assets.xcassets/AppIcon.appiconset/AppIcon.png",
      "tintColor": "8A5CF6",
      "versions": [
        {
          "version": "$VERSION",
          "date": "$DATE",
          "localizedDescription": "First iOS release.",
          "downloadURL": "$URL",
          "size": $SIZE
        }
      ],
      "permissions": [
        {
          "type": "microphone",
          "usageDescription": "Hushroom needs the microphone for voice and video calls."
        },
        {
          "type": "camera",
          "usageDescription": "Hushroom needs the camera for video calls and sharing photos."
        },
        {
          "type": "photos",
          "usageDescription": "Hushroom needs access to your photo library to share images."
        }
      ],
      "beta": false
    }
  ]
}
JSON
echo "▸ wrote $(dirname "$IPA")/altstore-source.json"
