import { test, expect } from 'vitest';
import {
  getCpuFlags,
  getCpuUsage,
  getDefaultNetworkId,
  getFileSystemUsage,
  getMemoryUsage,
  getNetworkUsage,
} from '../index.js';

test('native async system info APIs return shaped data', async () => {
  const cpu = await getCpuUsage();
  console.log('CPU Usage:', cpu);
  expect(cpu).toBeGreaterThanOrEqual(0);
  expect(cpu).toBeLessThanOrEqual(100);

  const cpuFlags = await getCpuFlags();
  console.log('CPU Flags:', cpuFlags);
  expect(Array.isArray(cpuFlags)).toBe(true);
  expect(cpuFlags.every((flag) => typeof flag === 'string' && flag.length > 0)).toBe(true);

  const memory = await getMemoryUsage();
  console.log('Memory Usage:', memory);
  expect(memory.total).toBeGreaterThanOrEqual(memory.used);
  expect(memory.total).toBeGreaterThanOrEqual(memory.free);

  const iface = await getDefaultNetworkId();
  console.log('Default Network Interface:', iface);
  expect(typeof iface).toBe('string');
  expect(iface.length).toBeGreaterThan(0);

  const network = await getNetworkUsage(iface);
  console.log('Network Usage:', network);
  expect(network.iface).toBe(iface);
  expect(network.ms).toBeGreaterThanOrEqual(0);

  const filesystem = await getFileSystemUsage();
  console.log('File System Usage:', filesystem);
  expect(filesystem.tIo).toBeGreaterThanOrEqual(filesystem.rIo);
  expect(filesystem.tIo).toBeGreaterThanOrEqual(filesystem.wIo);
});
