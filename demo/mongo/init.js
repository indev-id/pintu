db.getSiblingDB("catalog").products.insertMany([
  { name: "Coffee beans", price: 185000, stock: 40 },
  { name: "Grinder", price: 1250000, stock: 7 },
  { name: "Kettle", price: 450000, stock: 12 },
]);
db.getSiblingDB("admin").createUser({ user: "pintu_admin", pwd: "demo-pintu", roles: ["userAdminAnyDatabase", "hostManager"] });
