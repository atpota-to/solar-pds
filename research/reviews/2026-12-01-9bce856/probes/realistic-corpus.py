#!/usr/bin/env python3
"""Writes a corpus of records shaped as client libraries write them, with
`$type` given on nested objects and union members wherever generated code
puts it, and integers at the edges of what a JavaScript number holds, one
JSON object a line in the format of the 5799f60 review's validation corpus
(id, collection, rkey, raw, note). Run it through validation-reference.mjs
and the review13_probe_validate.rs probe, and compare with
validation-compare.py (all in research/reviews/2026-12-01-5799f60/probes).

    python3 -I realistic-corpus.py > realistic.jsonl
"""
import json

NOW = "2026-12-01T12:00:00.000Z"
DID = "did:plc:ewvi7nxzyoun6zhxrhs64oiz"
CID = "bafyreie5737gdxlw5i64vzichcalba3z2v5n6icifvx5xytvske7mr3hpm"
URI = f"at://{DID}/app.bsky.feed.post/3kaaaaaaaaaa2"
BLOB = {"$type": "blob", "ref": {"$link": "bafkreigh2akiscaildcqabsyg3dfr6chu3fgpregiymsck7e7aqa4s52zy"},
        "mimeType": "image/jpeg", "size": 123456}
VIDEO = {**BLOB, "mimeType": "video/mp4"}
SAFE = 2**53 - 1


def strong(typed=True, spelling="com.atproto.repo.strongRef"):
    return {**({"$type": spelling} if typed else {}), "uri": URI, "cid": CID}


def facet(typed_facet, typed_index, feature):
    f = {"index": {"byteStart": 0, "byteEnd": 5}, "features": [feature]}
    if typed_facet:
        f["$type"] = "app.bsky.richtext.facet"
    if typed_index:
        f["index"]["$type"] = "app.bsky.richtext.facet#byteSlice"
    return f


cases = []


def add(note, collection, record, rkey="3kaaaaaaaaaa2"):
    cases.append((note, collection, rkey, {"$type": collection, **record}))


post = "app.bsky.feed.post"
link = {"$type": "app.bsky.richtext.facet#link", "uri": "https://example.com"}
mention = {"$type": "app.bsky.richtext.facet#mention", "did": DID}
tag = {"$type": "app.bsky.richtext.facet#tag", "tag": "atproto"}
for tf in (False, True):
    for ti in (False, True):
        for feat in (link, mention, tag):
            add(f"post facet typed={tf} index typed={ti} {feat['$type']}", post,
                {"text": "hello world", "facets": [facet(tf, ti, feat)], "createdAt": NOW, "langs": ["en"]})
image = {"$type": "app.bsky.embed.images#image", "image": BLOB, "alt": "a cat",
         "aspectRatio": {"$type": "app.bsky.embed.defs#aspectRatio", "width": 1000, "height": 750}}
add("post images, every object typed", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.images", "images": [image]}, "createdAt": NOW})
add("post images, plain image objects", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.images", "images": [
        {"image": BLOB, "alt": "", "aspectRatio": {"width": 1, "height": 1}}]}, "createdAt": NOW})
add("post external, typed", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.external", "external": {
        "$type": "app.bsky.embed.external#external", "uri": "https://example.com", "title": "t",
        "description": "d", "thumb": BLOB}}, "createdAt": NOW})
add("post quote, strongRef typed", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.record", "record": strong()}, "createdAt": NOW})
add("post record with media, every object typed", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.recordWithMedia",
                           "record": {"$type": "app.bsky.embed.record", "record": strong()},
                           "media": {"$type": "app.bsky.embed.images", "images": [image]}},
     "createdAt": NOW})
add("post video, typed caption and aspect ratio", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.video", "video": VIDEO, "alt": "v",
                           "captions": [{"$type": "app.bsky.embed.video#caption", "lang": "en",
                                         "file": {**BLOB, "mimeType": "text/vtt", "size": 1000}}],
                           "aspectRatio": {"$type": "app.bsky.embed.defs#aspectRatio", "width": 16, "height": 9}},
     "createdAt": NOW})
add("post reply, replyRef and strongRefs typed", post,
    {"text": "r", "reply": {"$type": "app.bsky.feed.post#replyRef", "root": strong(), "parent": strong()},
     "createdAt": NOW})
add("post reply, untyped", post,
    {"text": "r", "reply": {"root": strong(False), "parent": strong(False)}, "createdAt": NOW})
add("post self labels, typed", post,
    {"text": "l", "labels": {"$type": "com.atproto.label.defs#selfLabels",
                             "values": [{"$type": "com.atproto.label.defs#selfLabel", "val": "porn"}]},
     "createdAt": NOW})
add("post tags", post, {"text": "t", "tags": ["a", "b"], "createdAt": NOW})
add("post facet byteEnd 2^53-1", post,
    {"text": "x", "facets": [{"index": {"byteStart": 0, "byteEnd": SAFE}, "features": [link]}], "createdAt": NOW})
add("post facet byteEnd 2^53", post,
    {"text": "x", "facets": [{"index": {"byteStart": 0, "byteEnd": SAFE + 1}, "features": [link]}], "createdAt": NOW})
add("post aspect ratio 2^53-1", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.images", "images": [
        {"image": BLOB, "alt": "", "aspectRatio": {"width": SAFE, "height": 1}}]}, "createdAt": NOW})
add("post aspect ratio -(2^53-1) (below minimum anyway)", post,
    {"text": "", "embed": {"$type": "app.bsky.embed.images", "images": [
        {"image": BLOB, "alt": "", "aspectRatio": {"width": -SAFE, "height": 1}}]}, "createdAt": NOW})
add("like, typed subject", "app.bsky.feed.like", {"subject": strong(), "createdAt": NOW})
add("like, via", "app.bsky.feed.like", {"subject": strong(), "via": strong(), "createdAt": NOW})
add("like, subject typed #main", "app.bsky.feed.like",
    {"subject": strong(spelling="com.atproto.repo.strongRef#main"), "createdAt": NOW})
add("repost, typed subject", "app.bsky.feed.repost", {"subject": strong(), "createdAt": NOW})
add("follow", "app.bsky.graph.follow", {"subject": DID, "createdAt": NOW})
add("block", "app.bsky.graph.block", {"subject": DID, "createdAt": NOW})
add("profile, every object typed", "app.bsky.actor.profile",
    {"displayName": "N", "description": "about me", "avatar": BLOB, "banner": BLOB,
     "labels": {"$type": "com.atproto.label.defs#selfLabels", "values": [{"val": "!no-unauthenticated"}]},
     "joinedViaStarterPack": strong(), "pinnedPost": strong(), "createdAt": NOW}, rkey="self")
add("threadgate, typed rules", "app.bsky.feed.threadgate",
    {"post": URI, "allow": [{"$type": "app.bsky.feed.threadgate#mentionRule"},
                            {"$type": "app.bsky.feed.threadgate#followerRule"},
                            {"$type": "app.bsky.feed.threadgate#followingRule"},
                            {"$type": "app.bsky.feed.threadgate#listRule", "list": f"at://{DID}/app.bsky.graph.list/3kaaaaaaaaaa2"}],
     "hiddenReplies": [URI], "createdAt": NOW})
add("postgate, typed rule", "app.bsky.feed.postgate",
    {"post": URI, "embeddingRules": [{"$type": "app.bsky.feed.postgate#disableRule"}],
     "detachedEmbeddingUris": [URI], "createdAt": NOW})
add("list, curate", "app.bsky.graph.list",
    {"purpose": "app.bsky.graph.defs#curatelist", "name": "L", "description": "d", "createdAt": NOW})
add("listitem", "app.bsky.graph.listitem",
    {"subject": DID, "list": f"at://{DID}/app.bsky.graph.list/3kaaaaaaaaaa2", "createdAt": NOW})
add("starterpack, typed feed items", "app.bsky.graph.starterpack",
    {"name": "S", "description": "d", "list": f"at://{DID}/app.bsky.graph.list/3kaaaaaaaaaa2",
     "feeds": [{"$type": "app.bsky.graph.starterpack#feedItem", "uri": f"at://{DID}/app.bsky.feed.generator/x"}],
     "createdAt": NOW})
add("feed generator", "app.bsky.feed.generator",
    {"did": "did:web:feed.example.com", "displayName": "F", "description": "d", "avatar": BLOB,
     "acceptsInteractions": True, "contentMode": "app.bsky.feed.defs#contentModeUnspecified", "createdAt": NOW})
add("labeler service, every object typed", "app.bsky.labeler.service",
    {"policies": {"$type": "app.bsky.labeler.defs#labelerPolicies", "labelValues": ["spam", "custom"],
                  "labelValueDefinitions": [{"$type": "com.atproto.label.defs#labelValueDefinition",
                                             "identifier": "custom", "severity": "inform", "blurs": "none",
                                             "defaultSetting": "warn", "adultOnly": False,
                                             "locales": [{"$type": "com.atproto.label.defs#labelValueDefinitionStrings",
                                                          "lang": "en", "name": "Custom", "description": "A label"}]}]},
     "createdAt": NOW}, rkey="self")
add("chat declaration", "chat.bsky.actor.declaration", {"allowIncoming": "following"}, rkey="self")
add("verification", "app.bsky.graph.verification",
    {"subject": DID, "handle": "alice.example.com", "displayName": "Alice", "createdAt": NOW})
add("actor status, typed live embed", "app.bsky.actor.status",
    {"status": "app.bsky.actor.status#live", "embed": {"$type": "app.bsky.embed.external", "external": {
        "uri": "https://example.com/live", "title": "Live", "description": "now"}},
     "durationMinutes": 60, "createdAt": NOW}, rkey="self")

for i, (note, collection, rkey, record) in enumerate(cases):
    print(json.dumps({"id": i, "collection": collection, "rkey": rkey, "raw": json.dumps(record), "note": note}))
