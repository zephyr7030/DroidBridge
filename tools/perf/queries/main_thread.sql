-- Longest slices on the main thread of each DroidBridge process.
select p.name as process, s.name, count(*) as n, round(sum(s.dur) / 1e6, 1) as total_ms, round(max(s.dur) / 1e6, 1) as max_ms
from slice s
join thread_track tt on s.track_id = tt.id
join thread t using (utid)
join process p using (upid)
where p.name like '%droidbridge%' and t.tid = p.pid and s.depth = 0
group by p.upid, s.name order by total_ms desc limit 25;
