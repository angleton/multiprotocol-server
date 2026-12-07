'use strict';

const { RestClient } = require('./rest-client');

async function main() {
  const client = new RestClient(process.env.REST_BASE_URL);
  const payload = process.env.REST_PAYLOAD ?? 'first-rest-test';

  const health = await client.health();
  if (health !== 'ok') {
    throw new Error(`Unexpected health response: ${health}`);
  }
  console.log(`GET /health: ${health}`);

  const hello = await client.hello(payload);
  if (hello !== 'REST message') {
    throw new Error(`Unexpected REST response: ${hello}`);
  }
  console.log(`GET /hello: ${hello}`);

  const telemetry = await client.telemetry();
  console.log('GET /telemetry:', JSON.stringify(telemetry, null, 2));
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
