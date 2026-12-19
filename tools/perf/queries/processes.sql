-- DroidBridge processes: lifetime, CPU time and how often they ran.
select p.pid, p.name,
  round((p.start_ts - (select start_ts from trace_bounds)) / 1e6) as start_ms,
  round(coalesce(sum(s.dur), 0) / 1e6, 1) as cpu_ms,
  round(100.0 * coalesce(sum(s.dur), 0) / (select end_ts - start_ts from trace_bounds), 1) as core_percent,
  count(s.ts) as slices
from process p
left join thread t using (upid)
left join sched s using (utid)
where p.name like '%droidbridge%' or p.name in ('/system/bin/surfaceflinger', 'system_server')
  or p.name like '%composer-service%'
group by p.upid order by cpu_ms desc;
