// The reference side of Hushroom's interop test (tests/interop_reference.rs).
//
// It runs the reference Cordn coordinator and any number of reference client
// sessions in one process, all on the relay the test names, and does what the
// test asks, one request at a time. Requests come as JSON lines on stdin and
// each answer goes out as one line on stdout behind MARK; anything else the
// libraries print goes to stderr.
//
// The test copies this file into the reference checkout's packages/cli/src,
// because the imports below only resolve from inside that package.

import { createInterface } from "node:readline";

import { ApplesauceRelayPool, PrivateKeySigner } from "@contextvm/sdk";
import { connectServer } from "@cordn/server";
import { nip44, verifyEvent } from "nostr-tools";

import {
  epochFingerprint,
  publishGroupDocument,
  publishMetaDocument,
  pullDocument,
  walkGroupChain,
} from "./multiDevice.ts";
import { NostrTipStore } from "./nostrTipStore.ts";
import { CliSession } from "./session.ts";

const MARK = "@@hushroom-interop ";

// stdout carries only answers.
console.log = console.info = console.debug = (...args) => console.error(...args);

const quietLogger = {
  debug() {},
  info() {},
  warn(bindings, message) {
    console.error("coordinator warning:", message, bindings);
  },
  error(bindings, message) {
    console.error("coordinator error:", message, bindings);
  },
};

let relay;
let server;
let serverPubkey;
let media;
const sessions = new Map();
// Each session's multi-device tip, kept so a republish replaces it.
const tips = new Map();

// The reference client keeps media wherever it is told to. Here that is the
// Blossom server the test runs, so both sides fetch a blob by its address.
const mediaStore = {
  async publish(blob) {
    const put = await fetch(`${media}/upload`, { method: "PUT", body: blob });
    if (!put.ok) throw new Error(`the media server refused a blob: ${put.status}`);
    return (await put.json()).url;
  },
  async fetch(url) {
    const got = await fetch(url);
    if (!got.ok) throw new Error(`the media server has no ${url}: ${got.status}`);
    return new Uint8Array(await got.arrayBuffer());
  },
};

// The tip as `NostrTipStore.readTip` reads it, waiting for the relay to
// say it has sent what it holds before closing the subscription: the
// reference closes it first, which a relay on a socket never answers.
async function readTip(tip, client) {
  const events = [];
  let resolveDone;
  const done = new Promise((resolve) => {
    resolveDone = resolve;
  });
  const handler = new ApplesauceRelayPool([relay]);
  const unsub = await handler.subscribe(
    [{ kinds: [tip.kind], authors: [tip.ephemeralPubkey], "#d": [tip.d] }],
    (event) => events.push(event),
    resolveDone,
  );
  await Promise.race([done, new Promise((resolve) => setTimeout(resolve, 5000))]);
  unsub();
  if (events.length === 0) return null;
  const latest = events.reduce((a, b) => (b.created_at > a.created_at ? b : a));
  const key = nip44.getConversationKey(
    Uint8Array.from(Buffer.from(client.privateKey, "hex")),
    client.stablePubkey,
  );
  const inner = JSON.parse(nip44.decrypt(latest.content, key));
  if (inner.pubkey !== client.stablePubkey || !verifyEvent(inner)) {
    throw new Error("the tip's inner event is not the owner's");
  }
  const groups = [];
  let metaAddress;
  for (const tag of inner.tags) {
    if (tag[0] !== "x") continue;
    if (tag[2] === "group") groups.push({ address: tag[1], gid: tag[3] });
    else if (tag[2] === "meta") metaAddress = tag[1];
  }
  const servers = inner.tags.filter((t) => t[0] === "server").map((t) => t[1]);
  return { groups, metaAddress, servers };
}

function session(name) {
  const found = sessions.get(name);
  if (!found) throw new Error(`no session named ${name}`);
  return found;
}

function shownMessage(message) {
  return {
    cursor: message.cursor,
    direction: message.direction,
    sender: message.sender,
    id: message.id,
    kind: message.kind,
    tags: message.tags,
    content: message.content,
  };
}

function shownGroup(client, alias) {
  const group = client.getGroup(alias);
  return {
    id: client.deriveGroupId(group.state),
    status: group.status,
    epoch: String(group.state.groupContext.epoch),
    metadata: group.metadata ?? null,
  };
}

const commands = {
  // The coordinator, on the test's relay. `media` is where blobs are kept,
  // when the test has media to send.
  async start({ relay: url, media: blobs }) {
    relay = url;
    media = blobs;
    const signer = new PrivateKeySigner();
    serverPubkey = await signer.getPublicKey();
    server = await connectServer({
      signer,
      relayHandler: [relay],
      logger: quietLogger,
    });
    return { serverPubkey };
  },

  // A client with a new identity, or with the identity `privateKey` names:
  // another device of that account.
  async session({ name, privateKey }) {
    const client = new CliSession({
      serverPubkey,
      relays: [relay],
      mediaStore: media ? mediaStore : undefined,
      privateKey,
    });
    sessions.set(name, client);
    return { pubkey: client.stablePubkey };
  },

  async genKeyPackage({ name, lastResort }) {
    const stored = await session(name).generateKeyPackage(undefined, {
      lastResort: Boolean(lastResort),
    });
    return { keyPackageRef: stored.keyPackageRef };
  },

  async createGroup({ name, alias, metadata }) {
    const client = session(name);
    await client.createGroup(alias, { metadata });
    return shownGroup(client, alias);
  },

  // The reference client keeps its own commit pending until the coordinator
  // hands it back, so each change is followed by a sync, as its tests do.
  async addMember({ name, alias, pubkey }) {
    const client = session(name);
    const added = await client.addMember(alias, pubkey);
    await client.syncGroup(alias);
    return { keyPackageReference: added.keyPackageReference };
  },

  async removeMember({ name, alias, pubkey }) {
    const client = session(name);
    await client.removeMember(alias, pubkey);
    await client.syncGroup(alias);
    return shownGroup(client, alias);
  },

  async updateMetadata({ name, alias, metadata }) {
    const client = session(name);
    await client.updateGroupMetadata(alias, metadata);
    await client.syncGroup(alias);
    return shownGroup(client, alias);
  },

  // The same change made from where the client stands, without asking the
  // coordinator first what it missed: the commit of a member who was a moment
  // behind. Its own catch-up is the only step left out.
  async updateMetadataBehind({ name, alias, metadata }) {
    const client = session(name);
    const catchUp = client.catchUpGroupIfNeeded;
    client.catchUpGroupIfNeeded = async () => {};
    try {
      await client.updateGroupMetadata(alias, metadata);
    } finally {
      client.catchUpGroupIfNeeded = catchUp;
    }
    return shownGroup(client, alias);
  },

  // Takes the one welcome waiting for this client and joins its group.
  async join({ name, alias }) {
    const client = session(name);
    const welcomes = await client.fetchWelcomes();
    if (welcomes.length !== 1) {
      throw new Error(`expected one welcome, found ${welcomes.length}`);
    }
    await client.acceptWelcome(welcomes[0].kp_ref, alias);
    return shownGroup(client, alias);
  },

  async send({ name, alias, text }) {
    const sent = await session(name).sendMessage(alias, text);
    return shownMessage(sent);
  },

  async sendMedia({ name, alias, base64, mime, filename, caption }) {
    const sent = await session(name).sendMedia(alias, {
      plaintext: new Uint8Array(Buffer.from(base64, "base64")),
      metadata: { mime, filename },
      caption,
    });
    return shownMessage(sent);
  },

  // Fetches the file a message carries and opens it.
  async readMedia({ name, alias, cursor }) {
    const read = await session(name).decryptMediaMessage(alias, cursor);
    return {
      base64: Buffer.from(read.plaintext).toString("base64"),
      metadata: read.metadata,
    };
  },

  // Fetches what is new, and says what the client now holds.
  async sync({ name, alias }) {
    const client = session(name);
    const received = await client.syncGroup(alias);
    return {
      received: received.map(shownMessage),
      messages: client.listMessages(alias).map(shownMessage),
      issues: client.listSyncIssues(alias),
      group: shownGroup(client, alias),
    };
  },

  // Follows the group's live stream from here on.
  async watch({ name, alias }) {
    await session(name).watchGroup(alias);
    return {};
  },

  async unwatch({ name, alias }) {
    await session(name).unwatchGroup(alias);
    return {};
  },

  // What the client holds, without asking the coordinator.
  async messages({ name, alias }) {
    const client = session(name);
    return {
      messages: client.listMessages(alias).map(shownMessage),
      issues: client.listSyncIssues(alias),
      group: shownGroup(client, alias),
    };
  },

  // Publishes the client's group documents and the tip that lists them
  // (Cordn multi-device 4, 6), on the relay given, with the documents on the
  // media server; a meta document too when `removed` is given. Gives the
  // pairing code another device of the account reads it with, and the
  // account's key, which that device signs in with.
  // With `connection`, the tip that pairing code names is written instead of
  // a new one: another device of the account publishing into it.
  async mdPublish({ name, aliases, removed, withMeta, tipRelay, connection }) {
    const client = session(name);
    const groups = [];
    for (const alias of aliases ?? []) {
      const gid = client.deriveGroupId(client.getGroup(alias).state);
      const published = await publishGroupDocument({ session: client, mediaStore, gid });
      groups.push({ gid, address: published.address });
    }
    let metaAddress;
    // With `withMeta`, a meta document even with no tombstones: it carries
    // the client's last-resort key package (11.5).
    if (removed || withMeta) {
      metaAddress = (
        await publishMetaDocument({ session: client, mediaStore, removed: removed ?? [] })
      ).address;
    }
    let tip = connection
      ? NostrTipStore.fromConnectionString(connection, {
          relayHandler: new ApplesauceRelayPool([tipRelay]),
          ownerPrivateKey: Uint8Array.from(Buffer.from(client.privateKey, "hex")),
          ownerPubkey: client.stablePubkey,
        })
      : tips.get(name);
    if (!tip) {
      tip = new NostrTipStore({
        relayHandler: new ApplesauceRelayPool([tipRelay]),
        ownerPrivateKey: Uint8Array.from(Buffer.from(client.privateKey, "hex")),
        ownerPubkey: client.stablePubkey,
      });
      tips.set(name, tip);
    }
    await tip.publishTip({ groups, metaAddress, servers: [media] });
    return {
      connection: tip.toConnectionString([tipRelay]),
      privateKey: client.privateKey,
      groups,
    };
  },

  // Sets a group up from a group document's fields, as a device of the
  // account seeds it (Cordn multi-device 9).
  async seed({ name, alias, gid, coordinator, clientState, cursor }) {
    const client = session(name);
    await client.seedGroupFromEntry(
      { schemaVersion: 1, type: "group", issuedAt: 0, gid, coordinator, clientState, cursor },
      alias,
    );
    return shownGroup(client, alias);
  },

  // Reads the tip a pairing code names, as another device of the account
  // (Cordn multi-device 6, 8): fetches each document it lists and takes it
  // in. Gives what came of each group under the alias `group-<n>`.
  async mdTake({ name, connection, tipRelay }) {
    const client = session(name);
    const tip = NostrTipStore.fromConnectionString(connection, {
      relayHandler: new ApplesauceRelayPool([tipRelay]),
      ownerPrivateKey: Uint8Array.from(Buffer.from(client.privateKey, "hex")),
      ownerPubkey: client.stablePubkey,
    });
    const pointer = await readTip(tip, client);
    if (!pointer) throw new Error("no tip found");
    const server = pointer.servers[0] ?? media;
    const pull = (address) =>
      pullDocument({
        address,
        mediaStore,
        addressToUrl: (a) => `${server}/${a}`,
        privateKeyHex: client.privateKey,
        ownerPubkey: client.stablePubkey,
      });
    const groups = [];
    for (const entry of pointer.groups) {
      const doc = await pull(entry.address);
      // With the chain, so the reference runs its whole fork procedure.
      const outcome = await client.applyDocumentEntry(doc, entry.address, {
        mediaStore,
        addressToUrl: (a) => `${server}/${a}`,
      });
      const held = client
        .listGroups()
        .find((g) => client.deriveGroupId(g.state) === entry.gid);
      groups.push({
        gid: entry.gid,
        outcome,
        alias: held?.alias ?? null,
        fingerprint: held ? epochFingerprint(held.state) : null,
      });
    }
    const meta = pointer.metaAddress ? await pull(pointer.metaAddress) : null;
    return { groups, meta };
  },

  // Takes in the last-resort key package of the meta document the tip a
  // pairing code names carries (Cordn multi-device 11.5), and nothing else
  // of it.
  async mdTakeKeyPackage({ name, connection, tipRelay }) {
    const client = session(name);
    const tip = NostrTipStore.fromConnectionString(connection, {
      relayHandler: new ApplesauceRelayPool([tipRelay]),
      ownerPrivateKey: Uint8Array.from(Buffer.from(client.privateKey, "hex")),
      ownerPubkey: client.stablePubkey,
    });
    const pointer = await readTip(tip, client);
    if (!pointer?.metaAddress) throw new Error("the tip has no meta document");
    const server = pointer.servers[0] ?? media;
    const meta = await pullDocument({
      address: pointer.metaAddress,
      mediaStore,
      addressToUrl: (a) => `${server}/${a}`,
      privateKeyHex: client.privateKey,
      ownerPubkey: client.stablePubkey,
    });
    const entry = meta.lastResortKeyPackage;
    const loaded = entry ? await client.loadLastResortKeyPackage(entry) : false;
    return { loaded, coordinators: entry?.coordinators ?? null };
  },

  // Catches a group up through the tip's `prev` chain for it (Cordn
  // multi-device 8.5): each epoch's messages read with that epoch's state.
  async mdCatchUp({ name, alias, connection, tipRelay }) {
    const client = session(name);
    const tip = NostrTipStore.fromConnectionString(connection, {
      relayHandler: new ApplesauceRelayPool([tipRelay]),
      ownerPrivateKey: Uint8Array.from(Buffer.from(client.privateKey, "hex")),
      ownerPubkey: client.stablePubkey,
    });
    const pointer = await readTip(tip, client);
    if (!pointer) throw new Error("no tip found");
    const group = client.getGroup(alias);
    const gid = client.deriveGroupId(group.state);
    const entry = pointer.groups.find((g) => g.gid === gid);
    if (!entry) throw new Error("the tip does not list the group");
    const server = pointer.servers[0] ?? media;
    const chain = await walkGroupChain({
      tipAddress: entry.address,
      groupId: gid,
      localEpoch: group.state.groupContext.epoch,
      mediaStore,
      addressToUrl: (a) => `${server}/${a}`,
      privateKeyHex: client.privateKey,
      ownerPubkey: client.stablePubkey,
    });
    const caught = await client.catchUpGroupFromChain(alias, chain);
    return {
      steps: chain.map((step) => ({ epoch: step.epoch.toString(), cursor: step.cursor })),
      received: caught.received.map(shownMessage),
      issues: caught.issues,
      group: shownGroup(client, alias),
    };
  },

  async stop() {
    await Promise.allSettled([...sessions.values()].map((client) => client.disconnect()));
    await server?.transport.close();
    return {};
  },
};

function answer(body) {
  process.stdout.write(`${MARK}${JSON.stringify(body)}\n`);
}

const lines = createInterface({ input: process.stdin });
for await (const line of lines) {
  if (!line.trim()) continue;
  let request;
  try {
    request = JSON.parse(line);
    const command = commands[request.cmd];
    if (!command) throw new Error(`unknown command ${request.cmd}`);
    answer({ id: request.id, ok: true, result: await command(request) });
  } catch (error) {
    answer({
      id: request?.id ?? null,
      ok: false,
      error: String(error?.stack ?? error),
    });
  }
  if (request?.cmd === "stop") break;
}
process.exit(0);
