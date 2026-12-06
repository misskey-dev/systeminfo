import { Bench } from 'tinybench';

import { getCpuUsage, getDefaultNetworkId, getNetworkUsage } from '../index.js';
import { currentLoad, networkStats } from 'systeminformation';

const b = new Bench();
const iface = await getDefaultNetworkId();
console.log('Default Network Interface:', await networkStats(iface));

b.add('SystemInformation cpu usage', async () => {
  return await currentLoad();
});

b.add('SystemInformation default network usage', async () => {
  return await networkStats(iface);
});

b.add('Native cpu usage', async () => {
  await getCpuUsage();
});

b.add('Native default network usage', async () => {
  await getNetworkUsage(iface);
});

await b.run();

console.table(b.table());
