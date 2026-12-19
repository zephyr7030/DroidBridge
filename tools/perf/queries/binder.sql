-- Binder calls that DroidBridge makes, by thread.
select p.name as process, t.name as thread, s.name, count(*) as n, round(sum(s.dur) / 1e6, 1) as total_ms, round(max(s.dur) / 1e6, 1) as max_ms
from slice s
join thread_track tt on s.track_id = tt.id
join thread t using (utid)
join process p using (upid)
where p.name like '%droidbridge%' and s.name like 'binder transaction%'
group by t.utid, s.name order by total_ms desc limit 25;
