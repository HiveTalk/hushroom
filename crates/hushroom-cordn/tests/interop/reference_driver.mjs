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

import { PrivateKeySigner } from "@contextvm/sdk";
import { connectServer } from "@cordn/server";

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

  // A client with a new identity.
  async session({ name }) {
    const client = new CliSession({
      serverPubkey,
      relays: [relay],
      mediaStore: media ? mediaStore : undefined,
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
