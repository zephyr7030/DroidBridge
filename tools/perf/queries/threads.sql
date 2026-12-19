-- The busiest DroidBridge threads.
select p.name as process, t.name as thread, round(sum(s.dur) / 1e6, 1) as cpu_ms, count(*) as wakeups
from sched s join thread t using (utid) join process p using (upid)
where p.name like '%droidbridge%'
group by t.utid order by cpu_ms desc limit 25;
