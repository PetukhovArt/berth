use anyhow::Result;
use berth_core::ClientRequest;
use serde_json::Value;

use crate::client::ONE_SHOT_REQ_ID;
use crate::store::{hub_name, hub_reply};

fn machines() -> Result<Value> {
    hub_reply(ClientRequest::ListMachines {
        req_id: ONE_SHOT_REQ_ID,
    })
}

fn words(list: &Value) -> String {
    list.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn capacity(facts: &Value) -> String {
    let capacity = &facts["capacity"];
    format!(
        "{}/{} running",
        capacity["running"].as_i64().unwrap_or(0),
        capacity["max"].as_i64().unwrap_or(0)
    )
}

pub fn run_list(json: bool) -> Result<()> {
    let listed = machines()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&listed)?);
        return Ok(());
    }
    let this = text(&listed["this"]["id"]).to_owned();
    for hub in listed["hubs"].as_array().cloned().unwrap_or_default() {
        println!("{}:", hub_name(text(&hub["hub"])));
        if let Some(error) = hub["error"].as_str() {
            println!("  {error}");
            continue;
        }
        for machine in hub["machines"].as_array().cloned().unwrap_or_default() {
            let live = if machine["live"].as_bool() == Some(true) {
                "live"
            } else {
                "offline"
            };
            let mark = if text(&machine["id"]) == this {
                "  (this machine)"
            } else {
                ""
            };
            let detail = &machine["detail"];
            if detail.is_object() {
                println!(
                    "  {}  {}  {live}  {}  {}  {}{mark}",
                    text(&machine["name"]),
                    text(&machine["owner_name"]),
                    text(&detail["team"]),
                    capacity(&detail["facts"]),
                    words(&detail["labels"]),
                );
            } else {
                println!(
                    "  {}  {}  {live}{mark}",
                    text(&machine["name"]),
                    text(&machine["owner_name"]),
                );
            }
        }
    }
    Ok(())
}

pub fn run_check() -> Result<()> {
    let listed = machines()?;
    let this = &listed["this"];
    let labels: Vec<&str> = this["labels"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let harnesses: Vec<&str> = labels
        .iter()
        .filter_map(|label| label.strip_prefix("harness:"))
        .collect();
    let isolation: Vec<&str> = labels
        .iter()
        .filter_map(|label| label.strip_prefix("isolation:"))
        .collect();
    println!(
        "machine     {} ({})",
        text(&this["name"]),
        text(&this["id"])
    );
    println!("labels      {}", labels.join(" "));
    println!("isolation   {}", isolation.join(" "));
    if harnesses.is_empty() {
        println!("harnesses   none found on the PATH");
    } else {
        println!("harnesses   {}", harnesses.join(" "));
    }
    println!("capacity    {}", capacity(&this["facts"]));
    println!("accepts     {}", words(&this["accepts"]));
    for hub in listed["hubs"].as_array().cloned().unwrap_or_default() {
        let name = hub_name(text(&hub["hub"]));
        match hub["error"].as_str() {
            Some(error) => println!("hub         {name}: {error}"),
            None => {
                let registered = hub["machines"]
                    .as_array()
                    .is_some_and(|machines| machines.iter().any(|m| m["id"] == this["id"]));
                let state = if registered {
                    "registered"
                } else {
                    "not registered yet"
                };
                println!("hub         {name}: {state}");
            }
        }
    }
    Ok(())
}
